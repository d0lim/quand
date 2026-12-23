//! What a study has tried so far. The more variants were tried, the less the
//! best one means, and held-out years are only worth something once.

use crate::strategies::{Allocation, Params};
use anyhow::Context;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub on: NaiveDate,
    pub strategy: String,
    /// Last day of data that was looked at.
    pub until: NaiveDate,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tried: Vec<Params>,
    /// The variant whose held-out years were looked at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened: Option<Params>,
}

pub struct Log {
    path: PathBuf,
    entries: Vec<Entry>,
}

impl Log {
    pub fn read(path: PathBuf) -> anyhow::Result<Self> {
        let text = match std::fs::read_to_string(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
            other => other.with_context(|| format!("cannot read {}", path.display()))?,
        };
        let parse = |(i, line)| {
            serde_json::from_str(line).with_context(|| format!("{} line {}", path.display(), i + 1))
        };
        let entries = text.lines().enumerate().map(parse).collect::<anyhow::Result<_>>()?;
        Ok(Log { path, entries })
    }

    /// Running the same thing again adds nothing.
    pub fn add(&mut self, entry: Entry) -> anyhow::Result<()> {
        if self.entries.iter().any(|e| Entry { on: entry.on, ..e.clone() } == entry) {
            return Ok(());
        }
        let context = || format!("cannot write {}", self.path.display());
        let mut file = OpenOptions::new().create(true).append(true).open(&self.path).with_context(context)?;
        writeln!(file, "{}", serde_json::to_string(&entry)?).with_context(context)?;
        self.entries.push(entry);
        Ok(())
    }

    /// How many different variants were ever tried, of any strategy.
    pub fn variants(&self) -> usize {
        let mut seen: Vec<(&str, &Params)> = Vec::new();
        for e in &self.entries {
            for params in &e.tried {
                if !seen.contains(&(&e.strategy, params)) {
                    seen.push((&e.strategy, params));
                }
            }
        }
        seen.len()
    }

    /// The first time held-out years were looked at.
    pub fn opening(&self) -> Option<&Entry> {
        self.entries.iter().find(|e| e.opened.is_some())
    }

    /// Last day that was used to choose between variants.
    pub fn chosen_until(&self) -> Option<NaiveDate> {
        self.entries.iter().filter(|e| e.opened.is_none()).map(|e| e.until).max()
    }
}

impl Entry {
    pub fn new(strategy: Allocation, until: NaiveDate) -> Self {
        let on = chrono::Local::now().date_naive();
        Entry { on, strategy: strategy.name(), until, tried: Vec::new(), opened: None }
    }
}

pub fn path(study: &Path) -> PathBuf {
    study.join("log.jsonl")
}
