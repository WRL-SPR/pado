//! How much of an agent's subscription limit is left, as far as Pado can tell.
//!
//! Some agents tell how much of a limit is used, and Pado takes that first: Claude Code sends a
//! `rate_limit_event` with the use of its five-hour and seven-day windows, and Codex writes
//! `rate_limits` (a short and a weekly window, in percent) beside its token counts. Those are
//! the account's own numbers, whatever was done with the agent elsewhere.
//!
//! Where an agent says nothing, Pado works from two things and says which one a number came
//! from: what the user says the limit is, and what Pado has seen happen: the tokens it had seen
//! the agent use when the agent said it had hit a limit. Both are kept on this computer and
//! neither leaves it. Only what Pado ran and saw reported is counted in those, so a limit learned
//! this way is a lower bound, and the screen calls it an estimate.
//!
//! Choosing by these numbers is not done here; they are what a judge that weighs cost is given.
use crate::Host;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;

/// How many lines each file keeps; older ones fall off.
pub const KEEP: usize = 1000;
/// How many hits are looked at when a limit is worked out: the newest.
const RECENT_HITS: usize = 5;
/// The windows the screen offers, in hours: five hours, a day, a week.
pub const HOURS: [u64; 3] = [5, 24, 168];
/// The window used when nothing says otherwise.
pub const DEFAULT_HOURS: u64 = 5;

/// Tokens an agent was seen to use, at a time (ms since 1970).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Use {
    pub agent: String,
    pub at: u64,
    pub tokens: u64,
}

/// An agent said it had hit a limit: how many tokens Pado had seen it use in the window before.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Hit {
    pub agent: String,
    pub at: u64,
    pub spent: u64,
    pub hours: u64,
}

/// A limit the user states: tokens in a window of hours. 0 tokens is no limit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setting {
    pub tokens: u64,
    pub hours: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The agent said so: its own account of how much of a window is used.
    Reported,
    /// The user said so.
    User,
    /// Worked out from the limits the agent has been seen to hit.
    Learned,
}

/// A window of use the agent itself reported: how much of it is used (0 to 1) and when it starts over.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub hours: u64,
    pub used: f64,
    /// When it starts over (ms since 1970), when said.
    pub resets_at: Option<u64>,
}

/// An agent's limit and how much of it has gone.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    /// 0 when the source gave a share and no tokens (what an agent reports).
    pub tokens: u64,
    pub hours: u64,
    pub spent: u64,
    pub source: Source,
    /// The share used, when the agent said it.
    pub share: Option<f64>,
    pub resets_at: Option<u64>,
}

impl Status {
    /// How much of the limit is used: 0 to 1 (more than 1 when it was passed).
    pub fn ratio(&self) -> f64 {
        match self.share {
            Some(share) => share,
            None if self.tokens == 0 => 0.0,
            None => self.spent as f64 / self.tokens as f64,
        }
    }
}

fn unix_ms(at: f64) -> Option<u64> {
    // Seconds or milliseconds, as the tool writes it.
    (at.is_finite() && at > 0.0).then(|| if at < 1.0e11 { (at * 1000.0) as u64 } else { at as u64 })
}

/// The windows an agent's event reports, when it is one that does: Claude Code's
/// `rate_limit_event` (use as a share, 0 to 1) or a Codex `token_count` with `rate_limits` (use in
/// percent). `now` turns "starts over in so many seconds" into a time. None for any other line.
pub fn reported_in(message: &Value, now: u64) -> Option<Vec<Window>> {
    let mut out = vec![];
    if message["type"] == "rate_limit_event" {
        let info = &message["rate_limit_info"];
        let mut take = |name: &str, hours: u64, v: &Value| {
            if let Some(used) = v["utilization"].as_f64().filter(|u| u.is_finite() && *u >= 0.0) {
                out.push(Window { hours, used: used.min(1.5), resets_at: v["resetsAt"].as_f64().and_then(unix_ms) });
            }
            let _ = name;
        };
        if let Some(windows) = info["unifiedWindows"].as_object() {
            for (name, v) in windows {
                match name.as_str() {
                    "five_hour" => take(name, 5, v),
                    n if n.starts_with("seven_day") => take(n, 168, v),
                    _ => {}
                }
            }
        } else {
            // Without the windows, the one the event is about.
            match info["rateLimitType"].as_str() {
                Some("five_hour") => take("five_hour", 5, info),
                Some(n) if n.starts_with("seven_day") => take(n, 168, info),
                _ => {}
            }
        }
    }
    let limits = message.get("payload").map(|p| &p["rate_limits"]).filter(|v| v.is_object()).or_else(|| Some(&message["rate_limits"]).filter(|v| v.is_object()));
    if let Some(limits) = limits {
        for key in ["primary", "secondary"] {
            let v = &limits[key];
            let (Some(percent), Some(minutes)) = (v["used_percent"].as_f64().filter(|p| p.is_finite() && *p >= 0.0), v["window_minutes"].as_f64().filter(|m| *m > 0.0)) else { continue };
            let resets_at = v["resets_at"].as_f64().and_then(unix_ms).or_else(|| v["resets_in_seconds"].as_f64().filter(|s| *s >= 0.0).map(|s| now + (s * 1000.0) as u64));
            out.push(Window { hours: ((minutes / 60.0).round() as u64).max(1), used: (percent / 100.0).min(1.5), resets_at });
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The window nearest to being used up, among those that have not started over by `now`.
pub fn tightest(windows: &[Window], now: u64) -> Option<&Window> {
    windows.iter().filter(|w| w.resets_at.is_none_or(|at| at > now)).max_by(|a, b| a.used.partial_cmp(&b.used).unwrap_or(std::cmp::Ordering::Equal))
}

/// Whether an agent's failure line says a limit was reached (the subscription's, not a turn that
/// ran long). Words the tools are known to use; anything else is an ordinary failure.
pub fn is_limit_message(text: &str) -> bool {
    let text = text.to_lowercase();
    ["usage limit", "limit reached", "reached your limit", "hit your limit", "hit your usage", "rate limit", "rate_limit", "quota", "too many requests", "사용량 한도", "한도에 도달"]
        .iter()
        .any(|word| text.contains(word))
}

/// Tokens the agent was seen to use in the `hours` before `now`.
pub fn spent_in(uses: &[Use], agent: &str, now: u64, hours: u64) -> u64 {
    let since = now.saturating_sub(hours.saturating_mul(3_600_000));
    uses.iter().filter(|u| u.agent == agent && u.at >= since && u.at <= now).map(|u| u.tokens).sum()
}

/// The limit the hits suggest: the middle of what was spent at the agent's newest hits (of the
/// given window). None when it has not been seen to hit one.
pub fn learned(hits: &[Hit], agent: &str, hours: u64) -> Option<u64> {
    let mut spent: Vec<u64> = hits.iter().rev().filter(|h| h.agent == agent && h.hours == hours && h.spent > 0).take(RECENT_HITS).map(|h| h.spent).collect();
    if spent.is_empty() {
        return None;
    }
    spent.sort_unstable();
    Some(spent[spent.len() / 2])
}

/// The agent's limit and how much of it is used: what the agent itself reported when it did, else
/// the user's own, else the one learned from hits. None when none of them says anything.
pub fn status(reported: &[Window], setting: Option<&Setting>, hits: &[Hit], uses: &[Use], agent: &str, now: u64) -> Option<Status> {
    if let Some(w) = tightest(reported, now) {
        return Some(Status { tokens: 0, hours: w.hours, spent: 0, source: Source::Reported, share: Some(w.used), resets_at: w.resets_at });
    }
    if let Some(s) = setting.filter(|s| s.tokens > 0) {
        let hours = if s.hours == 0 { DEFAULT_HOURS } else { s.hours };
        return Some(Status { tokens: s.tokens, hours, spent: spent_in(uses, agent, now, hours), source: Source::User, share: None, resets_at: None });
    }
    let hours = hits.iter().rev().find(|h| h.agent == agent && h.spent > 0).map(|h| h.hours)?;
    let tokens = learned(hits, agent, hours)?;
    Some(Status { tokens, hours, spent: spent_in(uses, agent, now, hours), source: Source::Learned, share: None, resets_at: None })
}

fn dir(host: &dyn Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("limits"))
}

fn append(host: &dyn Host, name: &str, line: &str) -> Result<(), String> {
    let dir = dir(host)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(name);
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| e.to_string())?;
    writeln!(out, "{line}").map_err(|e| e.to_string())?;
    drop(out);
    // Cut back now and then, not on every line.
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() > KEEP + KEEP / 4 {
        let kept = lines[lines.len() - KEEP..].join("\n") + "\n";
        let tmp = path.with_extension("jsonl.pado-tmp");
        std::fs::write(&tmp, kept).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn load_lines<T: serde::de::DeserializeOwned>(host: &dyn Host, name: &str) -> Vec<T> {
    let Ok(text) = dir(host).and_then(|d| std::fs::read_to_string(d.join(name)).map_err(|e| e.to_string())) else { return vec![] };
    let mut all: Vec<T> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let extra = all.len().saturating_sub(KEEP);
    all.drain(..extra);
    all
}

pub fn load_uses(host: &dyn Host) -> Vec<Use> {
    load_lines(host, "uses.jsonl")
}
pub fn load_hits(host: &dyn Host) -> Vec<Hit> {
    load_lines(host, "hits.jsonl")
}

/// Keeps that the agent was seen to use tokens. Nothing is kept for none.
pub fn note_use(host: &dyn Host, agent: &str, at: u64, tokens: u64) -> Result<Option<Use>, String> {
    if agent.trim().is_empty() || tokens == 0 {
        return Ok(None);
    }
    let used = Use { agent: agent.chars().take(80).collect(), at, tokens };
    append(host, "uses.jsonl", &serde_json::to_string(&used).map_err(|e| e.to_string())?)?;
    Ok(Some(used))
}

/// Keeps that the agent hit a limit at `at`, with what Pado had seen it use in the `hours` before.
/// Nothing is kept when Pado had seen it use nothing: that says nothing about where the limit is.
pub fn note_hit(host: &dyn Host, uses: &[Use], agent: &str, at: u64, hours: u64) -> Result<Option<Hit>, String> {
    let spent = spent_in(uses, agent, at, hours);
    if agent.trim().is_empty() || spent == 0 {
        return Ok(None);
    }
    let hit = Hit { agent: agent.chars().take(80).collect(), at, spent, hours };
    append(host, "hits.jsonl", &serde_json::to_string(&hit).map_err(|e| e.to_string())?)?;
    Ok(Some(hit))
}

const KEY: &str = "pado.limit.";

/// The limits the user stated, by agent.
pub fn settings(host: &dyn Host) -> std::collections::HashMap<String, Setting> {
    crate::appstate::load(host)
        .iter()
        .filter_map(|(key, value)| {
            let agent = key.strip_prefix(KEY)?.to_string();
            let tokens = value["tokens"].as_u64()?;
            let hours = value["hours"].as_u64().filter(|h| HOURS.contains(h)).unwrap_or(DEFAULT_HOURS);
            (tokens > 0).then_some((agent, Setting { tokens, hours }))
        })
        .collect()
}

/// States an agent's limit, or takes it back with None.
pub fn set_setting(host: &dyn Host, agent: &str, setting: Option<&Setting>) -> Result<(), String> {
    let value: Value = match setting.filter(|s| s.tokens > 0) {
        Some(s) => json!({"tokens": s.tokens, "hours": if HOURS.contains(&s.hours) { s.hours } else { DEFAULT_HOURS }}),
        None => Value::Null,
    };
    crate::appstate::set(host, format!("{KEY}{agent}"), value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirHost;

    const H: u64 = 3_600_000;

    fn used(agent: &str, hours_ago: u64, tokens: u64) -> Use {
        Use { agent: agent.into(), at: 1000 * H - hours_ago * H, tokens }
    }
    fn hit(agent: &str, spent: u64, hours: u64) -> Hit {
        Hit { agent: agent.into(), at: 1, spent, hours }
    }

    #[test]
    fn only_the_tools_words_for_a_limit_count() {
        assert!(is_limit_message("Claude AI usage limit reached|1700000000"));
        assert!(is_limit_message("You've hit your usage limit. Try again at 3pm"));
        assert!(is_limit_message("Rate limit exceeded"));
        assert!(is_limit_message("사용량 한도에 도달했어요"));
        // A login problem or a turn that ran long is not the subscription's limit.
        assert!(!is_limit_message("로그인이 필요해요"));
        assert!(!is_limit_message("max_tokens"));
        assert!(!is_limit_message(""));
    }

    #[test]
    fn spent_counts_one_agent_inside_the_window() {
        let uses = [used("claude", 1, 100), used("claude", 6, 1000), used("codex", 1, 7), used("claude", 0, 50)];
        let now = 1000 * H;
        assert_eq!(spent_in(&uses, "claude", now, 5), 150);
        assert_eq!(spent_in(&uses, "claude", now, 24), 1150);
        assert_eq!(spent_in(&uses, "codex", now, 5), 7);
        assert_eq!(spent_in(&uses, "nobody", now, 5), 0);
    }

    #[test]
    fn a_limit_is_learned_from_the_middle_of_what_was_spent_at_hits() {
        let hits = [hit("claude", 900, 5), hit("claude", 100, 24), hit("claude", 1000, 5), hit("claude", 5000, 5), hit("codex", 1, 5)];
        // The 24 hour hit is another window; of 900, 1000, 5000 the middle is 1000.
        assert_eq!(learned(&hits, "claude", 5), Some(1000));
        assert_eq!(learned(&hits, "claude", 24), Some(100));
        assert_eq!(learned(&hits, "claude", 168), None);
        assert_eq!(learned(&hits, "nobody", 5), None);
        // A hit with nothing seen before it says nothing.
        assert_eq!(learned(&[hit("claude", 0, 5)], "claude", 5), None);
    }

    #[test]
    fn what_the_user_says_comes_before_what_was_learned() {
        let uses = [used("claude", 1, 400)];
        let hits = [hit("claude", 1000, 5)];
        let now = 1000 * H;
        let learned_only = status(&[], None, &hits, &uses, "claude", now).unwrap();
        assert_eq!((learned_only.tokens, learned_only.hours, learned_only.spent, learned_only.source), (1000, 5, 400, Source::Learned));
        assert!((learned_only.ratio() - 0.4).abs() < 1e-9);
        let said = Setting { tokens: 2000, hours: 24 };
        let user = status(&[], Some(&said), &hits, &uses, "claude", now).unwrap();
        assert_eq!((user.tokens, user.hours, user.spent, user.source), (2000, 24, 400, Source::User));
        // No limit said and none seen: nothing to show. A setting of 0 is no setting.
        assert!(status(&[], None, &[], &uses, "claude", now).is_none());
        assert!(status(&[], Some(&Setting::default()), &[], &uses, "claude", now).is_none());
    }

    #[test]
    fn uses_hits_and_settings_are_kept_on_this_computer() {
        let base = std::env::temp_dir().join(format!("pado-core-limits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.clone());
        assert!(load_uses(&host).is_empty() && load_hits(&host).is_empty() && settings(&host).is_empty());
        // Nothing is kept for no tokens.
        assert_eq!(note_use(&host, "claude", 5, 0).unwrap(), None);
        let u = note_use(&host, "claude", 1000 * H - H, 300).unwrap().unwrap();
        assert_eq!(load_uses(&host), vec![u.clone()]);
        // A hit is kept with what was seen before it, and not when nothing was.
        let uses = load_uses(&host);
        let h = note_hit(&host, &uses, "claude", 1000 * H, 5).unwrap().unwrap();
        assert_eq!((h.spent, h.hours), (300, 5));
        assert_eq!(note_hit(&host, &uses, "codex", 1000 * H, 5).unwrap(), None);
        assert_eq!(load_hits(&host), vec![h]);
        // A stated limit is kept, an odd window falls back to the default, and 0 or None takes it back.
        set_setting(&host, "claude", Some(&Setting { tokens: 500_000, hours: 7 })).unwrap();
        assert_eq!(settings(&host).get("claude"), Some(&Setting { tokens: 500_000, hours: DEFAULT_HOURS }));
        set_setting(&host, "claude", Some(&Setting { tokens: 500_000, hours: 24 })).unwrap();
        assert_eq!(settings(&host).get("claude").map(|s| s.hours), Some(24));
        set_setting(&host, "claude", None).unwrap();
        assert!(settings(&host).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn what_the_agent_reports_is_read_from_its_own_lines() {
        use serde_json::json;
        let now = 1_700_000_000_000u64;
        // Claude Code: windows with a share used and when they start over (seconds).
        let claude = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed", "unifiedWindows": {"five_hour": {"utilization": 0.85, "resetsAt": 1_700_003_600u64}, "seven_day": {"utilization": 0.2, "resetsAt": 1_700_500_000u64}, "other": {"utilization": 0.9}}}});
        let w = reported_in(&claude, now).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].hours, w[0].used, w[0].resets_at), (5, 0.85, Some(1_700_003_600_000)));
        assert_eq!((w[1].hours, w[1].used), (168, 0.2));
        // Without the windows, the one the event is about; without a share, nothing.
        let flat = json!({"type": "rate_limit_event", "rate_limit_info": {"rateLimitType": "five_hour", "utilization": 0.5, "resetsAt": 1_700_003_600u64}});
        assert_eq!(reported_in(&flat, now).unwrap()[0].used, 0.5);
        let bare = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed", "resetsAt": 1_700_003_600u64}});
        assert!(reported_in(&bare, now).is_none());
        // Codex: percent, minutes, and a reset either as a time or as seconds from now.
        let codex = json!({"type": "event_msg", "payload": {"type": "token_count", "rate_limits": {"primary": {"used_percent": 42.0, "window_minutes": 299, "resets_in_seconds": 3600}, "secondary": {"used_percent": 22.0, "window_minutes": 10079, "resets_at": 1_700_500_000u64}}}});
        let w = reported_in(&codex, now).unwrap();
        assert_eq!((w[0].hours, w[0].used, w[0].resets_at), (5, 0.42, Some(now + 3_600_000)));
        assert_eq!((w[1].hours, w[1].used), (168, 0.22));
        // Any other line says nothing.
        assert!(reported_in(&json!({"type": "result"}), now).is_none());
    }

    #[test]
    fn the_agents_own_numbers_come_first_and_a_window_that_started_over_is_not_used() {
        let now = 1_700_000_000_000u64;
        let windows = [Window { hours: 5, used: 0.9, resets_at: Some(now + 1000) }, Window { hours: 168, used: 0.3, resets_at: Some(now + 99_999) }];
        let uses = [Use { agent: "claude".into(), at: now - 1000, tokens: 400 }];
        let said = Setting { tokens: 100, hours: 5 };
        // The tightest window, over what the user said.
        let s = status(&windows, Some(&said), &[], &uses, "claude", now).unwrap();
        assert_eq!((s.source, s.hours, s.share), (Source::Reported, 5, Some(0.9)));
        assert!((s.ratio() - 0.9).abs() < 1e-9);
        // Once that one started over, the other is the tightest.
        let later = status(&windows, None, &[], &uses, "claude", now + 5000).unwrap();
        assert_eq!((later.hours, later.share), (168, Some(0.3)));
        // All started over: back to what the user said.
        let all_over = status(&windows, Some(&said), &[], &uses, "claude", now + 200_000).unwrap();
        assert_eq!(all_over.source, Source::User);
    }
}
