//! Toss Securities Open API, daily candles only.
//! Spec: https://openapi.tossinvest.com/openapi-docs/latest/openapi.json

use anyhow::{Context, bail};
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use serde::Deserialize;
use std::{thread::sleep, time::Duration};

const BASE: &str = "https://openapi.tossinvest.com";

pub struct Client {
    agent: ureq::Agent,
    token: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DailyBar {
    /// Trading day at the exchange.
    pub date: NaiveDate,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Deserialize)]
struct Envelope {
    result: Page,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    candles: Vec<Candle>,
    next_before: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candle {
    timestamp: DateTime<FixedOffset>,
    open_price: String,
    high_price: String,
    low_price: String,
    close_price: String,
    volume: String,
    currency: String,
}

impl Candle {
    fn into_bar(self) -> anyhow::Result<DailyBar> {
        // Daily candles are stamped with midnight at the exchange, written in KST:
        // midnight in New York is 04:00 or 05:00 UTC, so the UTC date is the US one.
        let date = match self.currency.as_str() {
            "USD" => self.timestamp.with_timezone(&Utc).date_naive(),
            _ => self.timestamp.date_naive(),
        };
        let number = |s: &str| s.parse::<f64>().with_context(|| format!("{date}: bad number `{s}`"));
        Ok(DailyBar {
            date,
            open: number(&self.open_price)?,
            high: number(&self.high_price)?,
            low: number(&self.low_price)?,
            close: number(&self.close_price)?,
            volume: number(&self.volume)?,
        })
    }
}

impl Client {
    /// Issuing a token revokes the previous one for the same client id.
    pub fn login(id: &str, secret: &str) -> anyhow::Result<Self> {
        #[derive(Deserialize)]
        struct Token {
            access_token: String,
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .into();
        let mut response = agent.post(format!("{BASE}/oauth2/token")).send_form([
            ("grant_type", "client_credentials"),
            ("client_id", id),
            ("client_secret", secret),
        ])?;
        if response.status() != 200 {
            let status = response.status();
            bail!("Toss login failed ({status}): {}", response.body_mut().read_to_string()?);
        }
        let token: Token = response.body_mut().read_json()?;
        Ok(Client { agent, token: token.access_token })
    }

    /// The whole unadjusted daily history, oldest first.
    pub fn daily(&self, symbol: &str) -> anyhow::Result<Vec<DailyBar>> {
        let mut bars: Vec<DailyBar> = Vec::new();
        let mut before: Option<String> = None;
        loop {
            let page = self.page(symbol, before.as_deref())?;
            for candle in page.candles {
                let bar = candle.into_bar()?;
                // `before` is inclusive, so pages may overlap by one bar.
                if bars.last().is_none_or(|last| bar.date < last.date) {
                    bars.push(bar);
                }
            }
            if page.next_before.is_none() || page.next_before == before {
                break;
            }
            before = page.next_before;
        }
        bars.reverse();
        Ok(bars)
    }

    fn page(&self, symbol: &str, before: Option<&str>) -> anyhow::Result<Page> {
        for attempt in 0..6 {
            let mut request = self
                .agent
                .get(format!("{BASE}/api/v1/candles"))
                .header("Authorization", format!("Bearer {}", self.token))
                .query("symbol", symbol)
                .query("interval", "1d")
                .query("count", "200")
                .query("adjusted", "false");
            if let Some(before) = before {
                request = request.query("before", before);
            }
            let mut response = request.call()?;
            // The documented limit is 20 requests per second; stay well below it.
            sleep(Duration::from_millis(100));
            match response.status().as_u16() {
                200 => return Ok(response.body_mut().read_json::<Envelope>()?.result),
                429 | 500..=599 => {
                    let wait =
                        response.headers().get("Retry-After").and_then(|v| v.to_str().ok()?.parse().ok());
                    sleep(Duration::from_secs(wait.unwrap_or(1 << attempt)));
                }
                status => {
                    bail!("{symbol}: Toss returned {status}: {}", response.body_mut().read_to_string()?)
                }
            }
        }
        bail!("{symbol}: Toss kept refusing the request")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_exchange_dates() {
        let date = |timestamp: &str, currency: &str| {
            let json = format!(
                r#"{{"timestamp":"{timestamp}","openPrice":"1","highPrice":"1","lowPrice":"1","closePrice":"1","volume":"1","currency":"{currency}"}}"#
            );
            serde_json::from_str::<Candle>(&json).unwrap().into_bar().unwrap().date.to_string()
        };
        assert_eq!(date("2026-10-05T13:00:00+09:00", "USD"), "2026-10-05"); // summer time
        assert_eq!(date("2026-12-01T14:00:00+09:00", "USD"), "2026-12-01");
        assert_eq!(date("2026-03-25T00:00:00+09:00", "KRW"), "2026-03-25");
    }
}
