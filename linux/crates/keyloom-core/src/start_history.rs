//! Bounded crash-loop guard for the agent service: several starts close together mean it keeps crashing. After
//! `LIMIT` starts within `WINDOW` seconds the agent exits cleanly instead of running and stays stopped until the user
//! starts it again (the systemd unit restarts only on failure). Port of `StartHistory.swift`.

pub const WINDOW: f64 = 120.0;
pub const LIMIT: usize = 5;

/// Adds `now` to the history (seconds since 1970) and reports whether this start is the `LIMIT`-th in `WINDOW`.
/// Entries outside the window, or in the future (clock changes), are dropped; at most `LIMIT` entries are kept.
pub fn record(history: &[f64], now: f64) -> (Vec<f64>, bool) {
    let mut recent: Vec<f64> = history
        .iter()
        .copied()
        .filter(|&t| t <= now && now - t < WINDOW)
        .collect();
    recent.push(now);
    let crash_loop = recent.len() >= LIMIT;
    let keep = recent.split_off(recent.len().saturating_sub(LIMIT));
    (keep, crash_loop)
}

pub fn parse(text: &str) -> Vec<f64> {
    text.split(|c| matches!(c, '\u{A}'..='\u{D}' | '\u{85}' | '\u{2028}' | '\u{2029}'))
        .filter(|l| !l.is_empty())
        .filter_map(|l| l.parse().ok())
        .collect()
}

pub fn format(history: &[f64]) -> String {
    let mut s: String = history
        .iter()
        .map(|t| format!("{t:.3}"))
        .collect::<Vec<_>>()
        .join("\n");
    s.push('\n');
    s
}
