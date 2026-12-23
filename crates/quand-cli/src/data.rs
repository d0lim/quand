use anyhow::{Context, bail};
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, NaiveTime, Offset, Utc};
use quand_core::{Bar, Bars, Market};
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

pub struct Data {
    pub bars: Bars,
    /// Offset of the first timestamp, used to print times the way they came in.
    pub offset: FixedOffset,
}

pub fn read_file(path: &Path) -> anyhow::Result<Data> {
    let file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    read_csv(file).with_context(|| format!("cannot read {}", path.display()))
}

/// Loads `<dir>/<symbol>.csv` for every symbol.
pub fn read_market(dir: &Path, symbols: &[&str]) -> anyhow::Result<Market> {
    let load = |s: &&str| Ok((s.to_string(), read_file(&dir.join(format!("{s}.csv")))?.bars));
    Ok(Market::new(symbols.iter().map(load).collect::<anyhow::Result<Vec<_>>>()?, 0)?)
}

/// Columns are found by name, so order and extra columns do not matter.
/// `dividend` is optional.
fn read_csv(input: impl Read) -> anyhow::Result<Data> {
    let mut reader = csv::ReaderBuilder::new().trim(csv::Trim::All).from_reader(input);
    let headers = reader.headers()?.clone();
    let find = |name: &str| headers.iter().position(|h| h.eq_ignore_ascii_case(name));
    let column = |name: &str| find(name).with_context(|| format!("missing column `{name}`"));
    let ts = column("timestamp")?;
    let fields = [column("open")?, column("high")?, column("low")?, column("close")?, column("volume")?];
    let dividend = find("dividend");

    let mut offset = None;
    let mut bars = Vec::new();
    for record in reader.records() {
        let record = record?;
        let line = record.position().map_or(0, |p| p.line());
        let number = |i: usize| -> anyhow::Result<f64> {
            record[i].parse().with_context(|| format!("line {line}: `{}` is not a number", &record[i]))
        };
        let time = parse_time(&record[ts]).with_context(|| format!("line {line}"))?;
        offset.get_or_insert(*time.offset());
        let [open, high, low, close, volume] = fields;
        bars.push(Bar {
            ts: time.timestamp(),
            open: number(open)?,
            high: number(high)?,
            low: number(low)?,
            close: number(close)?,
            volume: number(volume)?,
            dividend: dividend.map_or(Ok(0.0), number)?,
        });
    }
    Ok(Data { bars: Bars::new(bars)?, offset: offset.unwrap_or(Utc.fix()) })
}

/// RFC 3339, or a bare date taken as midnight UTC.
fn parse_time(s: &str) -> anyhow::Result<DateTime<FixedOffset>> {
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t);
    }
    match s.parse::<NaiveDate>() {
        Ok(d) => Ok(d.and_time(NaiveTime::MIN).and_utc().fixed_offset()),
        Err(_) => bail!("`{s}` is not a timestamp (want 2026-03-25T09:01:00+09:00 or 2026-03-25)"),
    }
}

/// Values by (year, month).
pub type MonthlySeries = BTreeMap<(i32, u32), f64>;

/// A FRED download: a date column, a value column, blanks where unpublished.
pub fn read_fred(path: &Path) -> anyhow::Result<MonthlySeries> {
    let mut reader =
        csv::Reader::from_path(path).with_context(|| format!("cannot open {}", path.display()))?;
    let mut out = MonthlySeries::new();
    for record in reader.records() {
        let record = record?;
        let (date, value) = (&record[0], &record[1]);
        if !value.is_empty() && value != "." {
            let date: NaiveDate = date.parse().with_context(|| format!("bad date `{date}`"))?;
            out.insert(
                (date.year(), date.month()),
                value.parse().with_context(|| format!("bad value `{value}`"))?,
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_by_name_and_offset_kept() {
        let csv = "volume,close,Timestamp,open,high,low\n5,2,2026-03-25T09:01:00+09:00,1,3,1\n";
        let d = read_csv(csv.as_bytes()).unwrap();
        let bar = Bar { ts: 1_774_396_860, open: 1., high: 3., low: 1., close: 2., volume: 5., dividend: 0. };
        assert_eq!(d.bars.get(0), Some(bar));
        assert_eq!(d.offset.local_minus_utc(), 9 * 3600);
    }

    #[test]
    fn errors_say_where() {
        let err = |s: &str| format!("{:#}", read_csv(s.as_bytes()).err().unwrap());
        assert!(err("timestamp,open,high,low,close\n").contains("`volume`"));
        assert!(err("timestamp,open,high,low,close,volume\n2026-01-01,1,1,1,x,1\n").contains("line 2"));
        assert!(err("timestamp,open,high,low,close,volume\nyesterday,1,1,1,1,1\n").contains("yesterday"));
    }
}
