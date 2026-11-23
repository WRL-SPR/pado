//! What a turn took: how long, how many tokens, and what it cost. The cost is what the agent said
//! when it says (Claude Code reports one); otherwise it is estimated at API rates from a price
//! list carried as data (`assets/prices.json`, with the date it is as of), and always shown as an
//! estimate. A model the list doesn't know gets no cost at all rather than a guessed one.
use crate::i18n;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::OnceLock;

#[derive(Deserialize)]
pub struct Prices {
    #[serde(rename = "asOf")]
    pub as_of: String,
    models: Vec<Price>,
}

#[derive(Deserialize)]
struct Price {
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
    /// USD per million tokens.
    input: f64,
    output: f64,
    #[serde(rename = "cacheRead")]
    cache_read: Option<f64>,
}

pub fn prices() -> &'static Prices {
    static PRICES: OnceLock<Prices> = OnceLock::new();
    PRICES.get_or_init(|| serde_json::from_str(include_str!("../assets/prices.json")).expect("assets/prices.json"))
}

impl Prices {
    /// What `input`, `output` and `cached` tokens cost on `model` at the list's rates, in USD.
    /// None when the model isn't on the list, or tokens were read from the cache and the list
    /// has no price for that.
    pub fn estimate(&self, model: &str, input: u64, output: u64, cached: u64) -> Option<f64> {
        let model = model.trim().to_lowercase();
        if model.is_empty() {
            return None;
        }
        let price = self.models.iter().find(|p| model.contains(&p.id)).or_else(|| self.models.iter().find(|p| p.aliases.iter().any(|a| *a == model)))?;
        let cached_cost = match (cached, price.cache_read) {
            (0, _) => 0.,
            (_, Some(rate)) => cached as f64 * rate,
            (_, None) => return None,
        };
        Some((input as f64 * price.input + output as f64 * price.output + cached_cost) / 1_000_000.)
    }
}

/// The turn's numbers, to keep with the task: seconds, the tokens it added to the task's count,
/// and its cost (the agent's own, or estimated, or none).
pub fn turn_record(seconds: u64, before: &Value, after: &Value, model: &str, reported: Option<f64>) -> Value {
    let n = |v: &Value, key: &str| v[key].as_u64().unwrap_or(0);
    let (input, output, cached) = (n(after, "input").saturating_sub(n(before, "input")), n(after, "output").saturating_sub(n(before, "output")), n(after, "cached").saturating_sub(n(before, "cached")));
    let (cost, estimated) = match reported {
        Some(cost) => (Some(cost), false),
        None => (prices().estimate(model, input, output, cached), true),
    };
    json!({"kind": "usage", "seconds": seconds, "input": input, "output": output, "cached": cached, "cost": cost, "estimated": estimated})
}

/// A dollar amount as short as it can be read: $0.012, $0.43, $12.
pub fn dollars(cost: f64) -> String {
    if cost < 0.01 {
        format!("${cost:.3}")
    } else if cost < 100. {
        format!("${cost:.2}")
    } else {
        format!("${cost:.0}")
    }
}

/// The record in one line: "32초 · 입력 1.9만 · 출력 371 토큰 · $0.01", the cost marked when
/// estimated, with the date of the price list.
pub fn turn_line(record: &Value) -> String {
    let n = |key: &str| record[key].as_u64().unwrap_or(0);
    let mut parts = vec![crate::ui::seconds_text(n("seconds"))];
    if n("input") + n("output") + n("cached") > 0 {
        parts.push(i18n::tr!("usage.tokens", input = crate::ui::tokens_text(n("input") + n("cached")), output = crate::ui::tokens_text(n("output"))));
    }
    if let Some(cost) = record["cost"].as_f64() {
        parts.push(if record["estimated"].as_bool().unwrap_or(true) { i18n::tr!("usage.cost_estimated", cost = dollars(cost), date = prices().as_of.clone()) } else { dollars(cost) });
    }
    parts.join(" · ")
}

/// How long a turn has been going, as a clock: 0:07, 2:41, 1:02:03.
pub fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cost_is_estimated_only_from_a_known_price() {
        let p = prices();
        assert!(!p.as_of.is_empty());
        // A million tokens each way on Claude Opus 5.5: $4 in, $20 out.
        assert_eq!(p.estimate("claude-opus-5-5", 1_000_000, 1_000_000, 0), Some(24.));
        assert_eq!(p.estimate("opus", 1_000_000, 0, 1_000_000), Some(4.2));
        // An alias names only the current model, not an older one that contains its word.
        assert_eq!(p.estimate("claude-opus-4-8", 1000, 1000, 0), None);
        assert_eq!(p.estimate("gpt-5-codex", 1000, 1000, 0), None);
        assert_eq!(p.estimate("", 1000, 1000, 0), None);
        // A price list with no cache-read rate does not guess one.
        assert!(p.estimate("haiku", 1000, 1000, 0).is_some());
        assert_eq!(p.estimate("haiku", 1000, 1000, 10), None);
    }

    #[test]
    fn a_turn_is_told_in_one_line() {
        let before = json!({"input": 1000, "output": 100, "cached": 0});
        let after = json!({"input": 20000, "output": 471, "cached": 0});
        let said = turn_record(32, &before, &after, "", Some(0.0123));
        assert_eq!((said["input"].as_u64(), said["output"].as_u64(), said["estimated"].as_bool()), (Some(19000), Some(371), Some(false)));
        let line = turn_line(&said);
        assert!(line.contains("$0.01") && !line.contains(&prices().as_of), "{line}");
        // Estimated: marked, with the price list's date.
        let guessed = turn_record(5, &json!({}), &after, "claude-sonnet-5-5", None);
        assert!(turn_line(&guessed).contains(&prices().as_of));
        // Nothing known: the time alone.
        let bare = turn_record(5, &json!({}), &json!({}), "gpt-5", None);
        assert!(bare["cost"].is_null());
        assert_eq!(turn_line(&bare), crate::ui::seconds_text(5));
        // In the conversation it is a row of its own, after what the agent said.
        let rows = crate::workspace::talk_rows(&[json!({"kind": "text", "text": "done"}), said.clone()]);
        assert_eq!(rows.last().map(|r| r.0), Some(crate::workspace::TALK_USAGE));
        assert_eq!((clock(7), clock(161), clock(3723)), ("0:07".to_string(), "2:41".to_string(), "1:02:03".to_string()));
        assert_eq!((dollars(0.0042), dollars(0.43), dollars(1234.)), ("$0.004".to_string(), "$0.43".to_string(), "$1234".to_string()));
    }
}
