//! Rate limit windows as the UI words them, ported from `components/chat/RateLimits.tsx`.

use verre_proto::{AgentInfo, RateLimit, ThreadUsage};

pub struct Source<'a> {
    pub limits: &'a [RateLimit],
    /// Set when the limits are the agent's stored snapshot rather than the live thread's.
    pub updated_at: Option<i64>,
    pub provider: Option<&'a str>,
    pub source: Option<&'a str>,
}

/// The core picks the agent's own reading or the external feed; when the agent's own won, the
/// live thread's copy of it is fresher than the stored one.
pub fn source<'a>(usage: Option<&'a ThreadUsage>, agent: Option<&'a AgentInfo>) -> Source<'a> {
    let external = agent.is_some_and(|a| a.rate_limits_external);
    let provider = agent
        .filter(|_| !external)
        .and_then(|a| a.auth.provider.as_deref());
    let source = agent
        .filter(|_| external)
        .and_then(|a| a.rate_limits_source.as_deref());
    match usage.filter(|u| !external && !u.rate_limits.is_empty()) {
        Some(usage) => Source {
            limits: &usage.rate_limits,
            updated_at: None,
            provider,
            source,
        },
        None => Source {
            limits: agent.map_or(&[], |a| &a.rate_limits),
            updated_at: agent.and_then(|a| a.rate_limits_updated_at),
            provider,
            source,
        },
    }
}

/// The share shown, used or remaining, as a whole percentage.
pub fn percent(limit: &RateLimit, used: bool) -> u32 {
    let value = if used {
        limit.used_percent
    } else {
        100.0 - limit.used_percent
    };
    value.round().clamp(0.0, 100.0) as u32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Normal,
    Warning,
    Error,
}

pub fn level(limit: &RateLimit) -> Level {
    if limit.used_percent >= 100.0 {
        Level::Error
    } else if limit.used_percent >= 80.0 {
        Level::Warning
    } else {
        Level::Normal
    }
}

/// A rounded length of time, naming the translation that words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub key: &'static str,
    pub n: u64,
}

pub fn span(ms: i64) -> Span {
    let minutes = ((ms.max(0) as u64 + 30_000) / 60_000).max(1);
    if minutes < 60 {
        return Span {
            key: "time.minutes",
            n: minutes,
        };
    }
    let hours = (minutes + 30) / 60;
    if hours < 24 {
        return Span {
            key: "time.hours",
            n: hours,
        };
    }
    Span {
        key: "time.days",
        n: (hours + 12) / 24,
    }
}

/// When a window resets: already, or after a while.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reset {
    Done,
    In(Span),
}

pub fn reset(limit: &RateLimit, now: i64) -> Option<Reset> {
    let at = limit.resets_at?;
    Some(if at <= now {
        Reset::Done
    } else {
        Reset::In(span(at - now))
    })
}

/// How old a snapshot is; `None` inside `Some` means just now.
pub fn age(updated_at: Option<i64>, now: i64) -> Option<Option<Span>> {
    let age = now - updated_at?;
    Some((age >= 60_000).then(|| span(age)))
}

/// "codex (5h)", "5-hour" or "weekly" become "5h" or "7d". A group of several words keeps its
/// first ("Gemini 5h"), and its whole name when a sibling label would shorten the same way.
pub fn short_label<'a>(label: &str, siblings: impl IntoIterator<Item = &'a str>) -> String {
    let (window, group, short) = short_parts(label);
    let Some(group) = group else {
        return window;
    };
    let clash = siblings
        .into_iter()
        .any(|other| other != label && short_parts(other).2 == short);
    if clash {
        format!("{group} {window}")
    } else {
        short
    }
}

fn short_parts(label: &str) -> (String, Option<&str>, String) {
    let trimmed = label.trim();
    let named = trimmed.strip_suffix(')').and_then(|body| {
        body.char_indices()
            .filter(|&(at, c)| c == '(' && at > 0)
            .map(|(at, _)| (body[..at].trim_end(), &body[at + 1..]))
            .find(|(_, inner)| !inner.is_empty() && !inner.contains(')'))
    });
    let window = short_window(named.map_or(trimmed, |(_, inner)| inner.trim()));
    let group = named
        .map(|(group, _)| group.trim())
        .filter(|g| !g.is_empty());
    let short = match group {
        Some(group) if group.contains(char::is_whitespace) => format!(
            "{} {window}",
            group.split_whitespace().next().unwrap_or_default()
        ),
        _ => window.clone(),
    };
    (window, group, short)
}

fn short_window(inner: &str) -> String {
    let lower = inner.to_lowercase();
    if let Some(short) = worded_window(&lower) {
        return short;
    }
    match lower.as_str() {
        "weekly" => return "7d".into(),
        "daily" => return "1d".into(),
        _ => {}
    }
    let digits = lower.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
        let rest = lower[digits..].trim_start();
        let rest = rest.strip_prefix('-').unwrap_or(rest).trim_start();
        const UNITS: [&str; 16] = [
            "m", "min", "mins", "minute", "minutes", "h", "hr", "hrs", "hour", "hours", "d", "day",
            "days", "w", "wk", "wks",
        ];
        if UNITS.contains(&rest) || matches!(rest, "week" | "weeks") {
            return format!("{}{}", &lower[..digits], &rest[..1]);
        }
    }
    inner.to_owned()
}

/// "five_hour" or "2 weeks sonnet": a count, a unit and perhaps what it covers.
fn worded_window(lower: &str) -> Option<String> {
    const WORDS: [(&str, u64); 11] = [
        ("one", 1),
        ("two", 2),
        ("three", 3),
        ("four", 4),
        ("five", 5),
        ("six", 6),
        ("seven", 7),
        ("eight", 8),
        ("nine", 9),
        ("ten", 10),
        ("twelve", 12),
    ];
    let separator = |c: char| c == '_' || c == '-' || c.is_whitespace();
    let (count, rest) = lower.split_once(separator)?;
    let count = WORDS
        .iter()
        .find(|(word, _)| *word == count)
        .map(|(_, n)| *n)
        .or_else(|| count.parse().ok())?;
    let (unit, rest) = ["hour", "day", "week"]
        .iter()
        .find_map(|unit| rest.strip_prefix(unit).map(|rest| (*unit, rest)))?;
    let rest = rest.strip_prefix('s').unwrap_or(rest);
    let scope = if rest.is_empty() {
        String::new()
    } else {
        let scope = rest
            .strip_prefix(separator)
            .filter(|scope| !scope.is_empty())?;
        format!(" {}", scope.replace('_', " "))
    };
    Some(format!("{count}{}{scope}", &unit[..1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(used: f64, resets_at: Option<i64>) -> RateLimit {
        RateLimit {
            label: "5h".into(),
            used_percent: used,
            resets_at,
            detail: None,
        }
    }

    #[test]
    fn labels_shorten_to_a_window_and_stay_apart() {
        for (label, short) in [
            ("codex (5h)", "5h"),
            ("5-hour", "5h"),
            ("weekly", "7d"),
            ("Daily", "1d"),
            ("five_hour", "5h"),
            ("seven_day_opus", "7d opus"),
            ("2 weeks", "2w"),
            ("30 min", "30m"),
            ("90 minutes", "90m"),
            ("Gemini Models (5h)", "Gemini 5h"),
            ("Monthly credits", "Monthly credits"),
            ("tenfold", "tenfold"),
        ] {
            assert_eq!(short_label(label, []), short, "{label}");
        }
        let siblings = ["Gemini Pro (5h)", "Gemini Flash (5h)"];
        assert_eq!(short_label(siblings[0], siblings), "Gemini Pro 5h");
    }

    #[test]
    fn percentages_levels_and_times() {
        assert_eq!(percent(&limit(79.6, None), false), 20);
        assert_eq!(percent(&limit(120.0, None), true), 100);
        assert_eq!(level(&limit(79.9, None)), Level::Normal);
        assert_eq!(level(&limit(80.0, None)), Level::Warning);
        assert_eq!(level(&limit(100.0, None)), Level::Error);
        let in_ = |key, n| Some(Reset::In(Span { key, n }));
        assert_eq!(reset(&limit(0.0, None), 0), None);
        assert_eq!(reset(&limit(0.0, Some(5)), 5), Some(Reset::Done));
        assert_eq!(reset(&limit(0.0, Some(1)), 0), in_("time.minutes", 1));
        assert_eq!(
            reset(&limit(0.0, Some(90 * 60_000)), 0),
            in_("time.hours", 2)
        );
        assert_eq!(
            reset(&limit(0.0, Some(36 * 3_600_000)), 0),
            in_("time.days", 2)
        );
        assert_eq!(age(None, 0), None);
        assert_eq!(age(Some(0), 59_999), Some(None));
        assert_eq!(
            age(Some(0), 120_000),
            Some(Some(Span {
                key: "time.minutes",
                n: 2
            }))
        );
    }
}
