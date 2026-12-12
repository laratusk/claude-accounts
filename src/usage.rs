//! What is known about the usage windows of each account, as the statusline and the
//! StopFailure hook recorded it.

use std::path::PathBuf;

use chrono::{Local, TimeZone};
use serde_json::{Map, Value};

use crate::paths::{dir_safe, paths};
use crate::store::{now, pretty, read_json, write_atomic, Account};

pub fn usage_file(name: &str) -> PathBuf {
    paths().usage.join(format!("{}.json", dir_safe(name)))
}

pub fn read_usage(account: &Account) -> Map<String, Value> {
    match read_json(&usage_file(&account.name)) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

pub fn write_usage(account: &Account, patch: Map<String, Value>) {
    let mut next = read_usage(account);
    next.extend(patch);
    next.insert("updated_at".to_string(), Value::from(now()));
    let _ = write_atomic(&usage_file(&account.name), pretty(&Value::Object(next)).as_bytes(), None);
}

pub fn fmt_time(epoch: i64) -> String {
    Local.timestamp_opt(epoch, 0).single().map(|t| t.format("%a %H:%M").to_string()).unwrap_or_default()
}

#[derive(Clone, Copy)]
pub struct Window {
    pub title: &'static str,
    pub pct: f64,
    pub resets_at: Option<i64>,
}

pub struct UsageState {
    pub windows: Vec<Window>,
    pub peak: Option<Window>,
    /// The account cannot be used now: a window is full, or a request was rejected lately.
    pub limited: bool,
    pub resets_at: Option<i64>,
}

fn number(value: Option<&Value>) -> Option<f64> {
    value.filter(|v| v.is_number()).and_then(Value::as_f64)
}

pub fn usage_state(account: &Account) -> UsageState {
    let usage = read_usage(account);
    let t = now();
    let mut windows = Vec::new();
    for (key, title) in [("five_hour", "5h"), ("seven_day", "7d")] {
        let Some(window) = usage.get(key) else { continue };
        let Some(pct) = number(window.get("used_percentage")) else { continue };
        let resets_at = number(window.get("resets_at")).map(|n| n as i64).filter(|n| *n != 0);
        if resets_at.is_none_or(|at| at > t) {
            windows.push(Window { title, pct, resets_at });
        }
    }
    let full = windows.iter().filter(|w| w.pct >= 100.0).max_by_key(|w| w.resets_at.unwrap_or(0)).copied();
    let stamp = |key: &str| number(usage.get(key)).map(|n| n as i64).unwrap_or(0);
    let limited_at = stamp("limited_at");
    let recovered = stamp("rate_limits_at") > limited_at && full.is_none();
    let recent_hit = limited_at != 0 && t - limited_at < 5 * 3600 && !recovered;
    let peak = windows.iter().fold(None, |best: Option<Window>, w| match best {
        Some(b) if b.pct >= w.pct => Some(b),
        _ => Some(*w),
    });
    UsageState {
        limited: full.is_some() || recent_hit,
        resets_at: full.and_then(|w| w.resets_at).or(peak.and_then(|w| w.resets_at)),
        windows,
        peak,
    }
}

pub fn usage_text(account: &Account) -> String {
    let state = usage_state(account);
    if state.limited {
        return match state.resets_at {
            Some(at) => format!("LIMIT until {}", fmt_time(at)),
            None => "LIMIT".to_string(),
        };
    }
    state.windows.iter().map(|w| format!("{} {}%", w.title, w.pct.round())).collect::<Vec<_>>().join(" · ")
}

/// The state of an account that is limited or past the threshold, else None.
pub fn over_threshold(account: &Account, switch_at: Option<f64>) -> Option<UsageState> {
    let switch_at = switch_at?;
    let state = usage_state(account);
    (state.limited || state.peak.is_some_and(|p| p.pct >= switch_at)).then_some(state)
}
