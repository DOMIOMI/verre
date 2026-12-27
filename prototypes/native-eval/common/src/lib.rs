//! Data, command line and metric helpers shared by the prototypes.

pub mod data;

use std::{io::Write as _, path::PathBuf, sync::OnceLock, time::Instant};

pub use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario {
    /// Open at the bottom and stay open (manual use; `--hold` bounds it).
    Idle,
    /// Only the 108 KB message, then scroll through it.
    Big,
    /// Scroll from the bottom to the top of the whole thread.
    Scroll,
    /// Stream into the last message, pinned, then while scrolled up.
    Stream,
    /// Cross-message selection checks.
    Select,
}

#[derive(Clone, Debug)]
pub struct Args {
    pub scenario: Scenario,
    /// Seconds to stay open after the scenario's work. A scripted scenario
    /// then exits; `idle` with 0 keeps the window.
    pub hold: u64,
    pub out: Option<PathBuf>,
    /// Show this message at the top once open (idle scenario).
    pub at: Option<usize>,
    /// Big scenario: one list row per top-level Markdown block.
    pub chunk: bool,
    /// Leave the composer out, to see what it costs.
    pub composer: bool,
    /// First and last message of the selection checks.
    pub range: (usize, usize),
}

pub fn args() -> Args {
    let mut args = Args {
        scenario: Scenario::Idle,
        hold: 0,
        out: None,
        at: None,
        chunk: false,
        composer: true,
        // 251 messages, including the 108 KB one and a 600-line tool output.
        range: (900, 1150),
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || it.next().unwrap_or_default();
        match flag.as_str() {
            "--scenario" => {
                args.scenario = match value().as_str() {
                    "big" => Scenario::Big,
                    "scroll" => Scenario::Scroll,
                    "stream" => Scenario::Stream,
                    "select" => Scenario::Select,
                    _ => Scenario::Idle,
                }
            }
            "--hold" => args.hold = value().parse().unwrap_or(0),
            "--out" => args.out = Some(PathBuf::from(value())),
            "--chunk" => args.chunk = true,
            "--no-composer" => args.composer = false,
            "--at" => args.at = value().parse().ok(),
            "--from" => args.range.0 = value().parse().unwrap_or(args.range.0),
            "--to" => args.range.1 = value().parse().unwrap_or(args.range.1),
            _ => {}
        }
    }
    args
}

/// Prints `EVENT <name> <json>` for the harness and appends it to `--out`.
pub fn emit(args: &Args, name: &str, value: Value) {
    let line = format!("EVENT {name} {value}\n");
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(line.as_bytes());
    let _ = stdout.flush();
    if let Some(path) = &args.out {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

static MAIN_START: OnceLock<Instant> = OnceLock::new();

/// Call first thing in `main`.
pub fn mark_start() {
    MAIN_START.get_or_init(Instant::now);
}

/// Milliseconds since the process was created, loader time included.
pub fn process_age_ms() -> f64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::FILETIME,
            System::{
                SystemInformation::GetSystemTimePreciseAsFileTime,
                Threading::{GetCurrentProcess, GetProcessTimes},
            },
        };
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user, mut now) =
            (zero, zero, zero, zero, zero);
        unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            );
            GetSystemTimePreciseAsFileTime(&mut now);
        }
        let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
        (ticks(now).saturating_sub(ticks(created))) as f64 / 10_000.0
    }
    #[cfg(not(windows))]
    {
        MAIN_START
            .get()
            .map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0)
    }
}

/// User plus kernel CPU time of this process, all threads.
pub fn process_cpu_ms() -> f64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::FILETIME,
            System::Threading::{GetCurrentProcess, GetProcessTimes},
        };
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            );
        }
        let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
        (ticks(kernel) + ticks(user)) as f64 / 10_000.0
    }
    #[cfg(not(windows))]
    {
        // utime and stime of /proc/self/stat, in 10 ms ticks.
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
        let fields: Vec<&str> = stat
            .rsplit(')')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        let ticks = |i: usize| {
            fields
                .get(i)
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        (ticks(11) + ticks(12)) * 10.0
    }
}

pub fn summary(samples: &[f64]) -> Value {
    if samples.is_empty() {
        return json!({ "n": 0 });
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = |p: f64| sorted[((sorted.len() - 1) as f64 * p).round() as usize];
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    json!({
        "n": sorted.len(),
        "p50": round(at(0.50)),
        "p95": round(at(0.95)),
        "p99": round(at(0.99)),
        "max": round(sorted[sorted.len() - 1]),
        "mean": round(sorted.iter().sum::<f64>() / sorted.len() as f64),
    })
}

/// Byte-for-byte comparison, reporting where two texts first differ.
pub fn compare(expected: &str, actual: &str) -> Value {
    let same = expected
        .bytes()
        .zip(actual.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let excerpt = |s: &str| {
        let mut start = same.saturating_sub(40).min(s.len());
        while !s.is_char_boundary(start) {
            start -= 1;
        }
        s[start..].chars().take(90).collect::<String>()
    };
    let identical = expected == actual;
    let mut value = json!({
        "identical": identical,
        "expectedBytes": expected.len(),
        "actualBytes": actual.len(),
        "commonPrefixBytes": same,
    });
    if !identical {
        value["expectedAt"] = json!(excerpt(expected));
        value["actualAt"] = json!(excerpt(actual));
    }
    value
}
