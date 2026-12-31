//! Port of `apps/web/src/lib/format.ts`. Calendar dates need the local time zone, so the UI
//! formats those itself.

use std::{borrow::Cow, collections::HashMap, fmt::Write as _};

use verre_proto::{Project, ThreadSource};

use crate::i18n;

/// The heading over a request's `detail`: what its title says besides that detail, which is shown
/// whole below. `None` when the title says nothing else.
pub fn request_heading<'a>(title: &'a str, detail: Option<&str>) -> Option<&'a str> {
    let title = title.trim();
    let Some(detail) = detail.map(str::trim).filter(|detail| !detail.is_empty()) else {
        return Some(title);
    };
    let quotes = ['`', '"', '\'', '”', '」'];
    let before = title
        .strip_suffix(detail)
        .or_else(|| title.trim_end_matches(quotes).strip_suffix(detail));
    let Some(before) = before.filter(|before| !before.ends_with(char::is_alphanumeric)) else {
        return Some(title);
    };
    let heading = before.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '`' | '"' | '\'' | '“' | '「' | ':' | '：')
    });
    (!heading.is_empty()).then_some(heading)
}

/// Port of `lib/hiddenText.ts`: characters that change how text looks without showing
/// themselves, spelled out as `⟨U+202E⟩`. A joiner after a non-ASCII character is ordinary
/// writing (emoji, Persian, Hindi) and stays.
pub fn reveal_hidden(text: &str) -> Cow<'_, str> {
    let hidden = |at: usize, char: char| match char {
        '\t' | '\n' => false,
        '\r' => !text[at + 1..].starts_with('\n'),
        '\u{200c}' | '\u{200d}' => text[..at].chars().next_back().is_none_or(|c| c.is_ascii()),
        '\u{ad}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{200b}' | '\u{200e}'
        | '\u{200f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' => true,
        '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}'
        | '\u{fff9}'..='\u{fffb}'
        | '\u{e0000}'..='\u{e007f}' => true,
        char => char.is_control(),
    };
    if !text.char_indices().any(|(at, char)| hidden(at, char)) {
        return Cow::Borrowed(text);
    }
    let mut shown = String::with_capacity(text.len() + 16);
    for (at, char) in text.char_indices() {
        if hidden(at, char) {
            let _ = write!(shown, "⟨U+{:04X}⟩", u32::from(char));
        } else {
            shown.push(char);
        }
    }
    Cow::Owned(shown)
}

#[cfg(test)]
#[test]
fn spells_out_hidden_characters_and_leaves_ordinary_writing() {
    for (text, shown) in [
        ("rm -rf \u{202e}/tmp\u{202c}", "rm -rf ⟨U+202E⟩/tmp⟨U+202C⟩"),
        ("no\u{200b}tes.txt", "no⟨U+200B⟩tes.txt"),
        ("safe\rrm x", "safe⟨U+000D⟩rm x"),
        ("tag\u{e0041}", "tag⟨U+E0041⟩"),
        ("a\u{200d}b", "a⟨U+200D⟩b"),
    ] {
        assert_eq!(reveal_hidden(text), shown);
    }
    for text in [
        "cat <<EOF\r\n\tline\nEOF",
        "👩\u{200d}💻 done",
        "می\u{200c}خواهم",
        "é ü 中文",
    ] {
        assert_eq!(reveal_hidden(text), text);
    }
}

/// Which translation and count describe how long ago something was; `None` for a week-old or
/// older time within a month, and `Date` beyond that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelativeTime {
    Now,
    Minutes(u64),
    Hours(u64),
    Days(u64),
    Weeks(u64),
    Date,
}

fn round_div(value: u64, divisor: u64) -> u64 {
    (value + divisor / 2) / divisor
}

pub fn relative_time(ts: i64, now: i64) -> RelativeTime {
    let seconds = ((now - ts).max(0) as u64 + 500) / 1000;
    if seconds < 45 {
        return RelativeTime::Now;
    }
    let minutes = round_div(seconds, 60);
    if minutes < 60 {
        return RelativeTime::Minutes(minutes);
    }
    let hours = round_div(minutes, 60);
    if hours < 24 {
        return RelativeTime::Hours(hours);
    }
    let days = round_div(hours, 24);
    if days < 7 {
        return RelativeTime::Days(days);
    }
    if days < 30 {
        return RelativeTime::Weeks(round_div(days, 7));
    }
    RelativeTime::Date
}

/// `trv` looks up and fills a message, as the web passes its translator.
pub fn duration(ms: u64, trv: impl Fn(&str, &[(&str, &str)]) -> String) -> String {
    let seconds = (ms + 500) / 1000;
    let (minutes, rest) = (seconds / 60, (seconds % 60).to_string());
    if seconds < 60 {
        return trv("duration.seconds", &[("s", &seconds.to_string())]);
    }
    if minutes < 60 {
        return trv(
            "duration.minutes",
            &[("m", &minutes.to_string()), ("s", &rest)],
        );
    }
    trv(
        "duration.hours",
        &[
            ("h", &(minutes / 60).to_string()),
            ("m", &(minutes % 60).to_string()),
        ],
    )
}

/// How long a tool approval waits before it is declined.
pub fn wait(seconds: u32, trv: impl Fn(&str, &[(&str, &str)]) -> String) -> String {
    if seconds >= 60 && seconds.is_multiple_of(60) {
        trv("time.minutes", &[("n", &(seconds / 60).to_string())])
    } else {
        duration(u64::from(seconds) * 1000, trv)
    }
}

/// The end of a name that stays readable when its middle gives way: the extension and a few
/// characters before it.
pub fn split_name(name: &str) -> (&str, &str) {
    let count = name.chars().count();
    let extension = name
        .rfind('.')
        .filter(|&dot| dot > 0)
        .map_or(0, |dot| name[dot..].chars().count());
    let tail = 4 + if extension <= 10 { extension } else { 0 };
    if count <= tail * 2 {
        return ("", name);
    }
    let at = name
        .char_indices()
        .nth(count - tail)
        .map_or(name.len(), |(at, _)| at);
    name.split_at(at)
}

pub fn countdown(ms: i64) -> String {
    let seconds = (ms.max(0) as u64).div_ceil(1000);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn trim_zero(value: String) -> String {
    value
        .strip_suffix(".0")
        .map_or(value.clone(), str::to_owned)
}

pub fn tokens(n: u64) -> String {
    if n < 1000 {
        n.to_string()
    } else if n < 1_000_000 {
        let precision = usize::from(n < 10_000);
        format!(
            "{}k",
            trim_zero(format!("{:.precision$}", n as f64 / 1000.0))
        )
    } else {
        format!("{}M", trim_zero(format!("{:.1}", n as f64 / 1_000_000.0)))
    }
}

pub fn bytes(n: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if n < 1024 {
        format!("{n} B")
    } else if n < MIB {
        let precision = usize::from(n < 10 * 1024);
        format!(
            "{} KB",
            trim_zero(format!("{:.precision$}", n as f64 / 1024.0))
        )
    } else if n < 1024 * MIB {
        format!("{} MB", trim_zero(format!("{:.1}", n as f64 / MIB as f64)))
    } else {
        format!(
            "{} GB",
            trim_zero(format!("{:.1}", n as f64 / (1024 * MIB) as f64))
        )
    }
}

/// A link the Markdown view opens by its own rules for files and pages.
pub fn link_markdown(uri: &str, name: Option<&str>) -> String {
    let label = name
        .or(Some(basename(uri)))
        .filter(|name| !name.is_empty())
        .unwrap_or(uri);
    let mut out = String::from("[");
    for c in label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
    {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>') {
            out.push('\\');
        }
        out.push(c);
    }
    let uri = uri
        .replace('<', "%3C")
        .replace('>', "%3E")
        .replace('\n', "%0A");
    out + "](<" + &uri + ">)"
}

pub fn basename(path: &str) -> &str {
    path.split(['\\', '/'])
        .rfind(|part| !part.is_empty())
        .unwrap_or(path)
}

/// For projects that share a name, the nearest folder above each that none of the others has at
/// that height: `api` in `northwind/services` and in `contoso/services` are told apart by
/// `northwind` and `contoso`.
pub fn project_places(projects: &[Project]) -> HashMap<&str, String> {
    let parents = |project: &Project| -> Vec<String> {
        let parts = project.path.split(['\\', '/']).rev();
        let parts = parts.filter(|part| !part.is_empty());
        parts.skip(1).map(str::to_owned).collect()
    };
    let mut named: HashMap<String, Vec<(&str, Vec<String>)>> = HashMap::new();
    for project in projects {
        named
            .entry(project.name.to_lowercase())
            .or_default()
            .push((&project.path, parents(project)));
    }
    let mut places = HashMap::new();
    for same in named.values().filter(|same| same.len() > 1) {
        for (at, (path, own)) in same.iter().enumerate() {
            let unique = own.iter().enumerate().find(|(height, parent)| {
                same.iter().enumerate().all(|(other, (_, parents))| {
                    other == at
                        || parents
                            .get(*height)
                            .is_none_or(|p| p.to_lowercase() != parent.to_lowercase())
                })
            });
            let place = unique.map_or_else(
                || own.iter().rev().cloned().collect::<Vec<_>>().join("/"),
                |(_, parent)| parent.clone(),
            );
            places.insert(*path, place);
        }
    }
    places
}

/// The project `cwd` belongs to, told apart from others of its name.
pub fn project_label(projects: &[Project], cwd: &str) -> String {
    let Some(project) = projects.iter().find(|p| same_path(&p.path, cwd)) else {
        return basename(cwd).to_owned();
    };
    match project_place(projects, cwd) {
        Some(place) => format!("{} · {place}", project.name),
        None => project.name.clone(),
    }
}

/// What tells the project at `cwd` apart from others of its name, when there are any.
pub fn project_place(projects: &[Project], cwd: &str) -> Option<String> {
    let project = projects.iter().find(|p| same_path(&p.path, cwd))?;
    project_places(projects).remove(project.path.as_str())
}

/// `path` as shown: without the `\\?\` prefix Windows adds to long paths.
pub fn display_path(path: Option<&str>) -> &str {
    let path = path.unwrap_or_default();
    path.strip_prefix(r"\\?\").unwrap_or(path)
}

/// `path` with the user's home folder written as `~`.
pub fn tilde_path(path: &str, home: &str) -> String {
    let root = home.trim_end_matches(['\\', '/']);
    if root.is_empty() {
        return path.to_owned();
    }
    let matches = path
        .get(..root.len())
        .is_some_and(|prefix| prefix.to_lowercase() == root.to_lowercase())
        && matches!(path[root.len()..].chars().next(), None | Some('/' | '\\'));
    if matches {
        format!("~{}", &path[root.len()..])
    } else {
        path.to_owned()
    }
}

pub fn relative_to_cwd(path: &str, cwd: &str) -> String {
    if cwd.is_empty() {
        return path.to_owned();
    }
    let normalized = path.replace('\\', "/");
    let root = cwd.replace('\\', "/");
    let root = root.strip_suffix('/').unwrap_or(&root);
    let prefix = format!("{}/", root.to_lowercase());
    if normalized.to_lowercase().starts_with(&prefix) {
        normalized
            .get(root.len() + 1..)
            .map_or_else(|| normalized.clone(), str::to_owned)
    } else {
        normalized
    }
}

/// Agents report versions as `name 1.2.3 (hash)` or plain `1.2.3`; show the number.
pub fn short_version(version: &str) -> &str {
    let bytes = version.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if !bytes[start].is_ascii_digit() {
            start += 1;
            continue;
        }
        let digits = |mut at: usize| {
            while at < bytes.len() && bytes[at].is_ascii_digit() {
                at += 1;
            }
            at
        };
        let mut end = digits(start);
        let mut groups = 0;
        while bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
            end = digits(end + 1);
            groups += 1;
        }
        if groups == 0 {
            start = end;
            continue;
        }
        if matches!(bytes.get(end), Some(b'-' | b'+')) {
            let mut suffix = end + 1;
            while bytes
                .get(suffix)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'.')
            {
                suffix += 1;
            }
            if suffix > end + 1 {
                end = suffix;
            }
        }
        return &version[start..end];
    }
    version
}

fn is_windows_path(raw: &str) -> bool {
    if raw.starts_with("\\\\?\\") {
        return true;
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return matches!(bytes.get(2), None | Some(b'\\' | b'/'));
    }
    bytes.len() >= 3 && raw.starts_with("\\\\") && bytes[2] != b'\\'
}

/// Platform-aware canonical key for comparing workspace paths across Windows and POSIX.
pub fn path_key(path: &str) -> String {
    let raw = path.trim();
    if raw.is_empty() {
        return String::new();
    }
    if is_windows_path(raw) {
        let mut cleaned = raw.to_owned();
        if cleaned
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("\\\\?\\UNC\\"))
        {
            cleaned = format!("\\\\{}", &cleaned[8..]);
        } else if let Some(rest) = cleaned.strip_prefix("\\\\?\\") {
            cleaned = rest.to_owned();
        }
        cleaned = cleaned.replace('\\', "/");
        // `//server` alone keeps its form, as do drive roots.
        let server_only = cleaned
            .strip_prefix("//")
            .is_some_and(|rest| !rest.trim_end_matches('/').contains('/') && !rest.is_empty());
        if cleaned.len() > 3 && !server_only {
            cleaned = cleaned.trim_end_matches('/').to_owned();
        } else if cleaned.len() == 2 && cleaned.ends_with(':') {
            cleaned.push('/');
        }
        return cleaned.to_lowercase();
    }
    if raw.len() > 1 {
        raw.trim_end_matches('/').to_owned()
    } else {
        raw.to_owned()
    }
}

pub fn same_path(a: &str, b: &str) -> bool {
    let left = path_key(a);
    !left.is_empty() && left == path_key(b)
}

/// Text for a label that stays on one line, as `white-space: nowrap` shows it: newlines and runs
/// of spaces become one space.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a saved picture is called: its own name, given its format's extension when the name has
/// no image one.
pub fn image_file_name(name: Option<&str>, extension: &str) -> String {
    const IMAGE: [&str; 9] = [
        "png", "jpg", "jpeg", "webp", "gif", "avif", "bmp", "ico", "svg",
    ];
    let name = name.filter(|name| !name.is_empty()).unwrap_or("image");
    let named = name
        .rsplit_once('.')
        .is_some_and(|(_, found)| IMAGE.iter().any(|known| found.eq_ignore_ascii_case(known)));
    if named {
        name.to_owned()
    } else {
        format!("{name}.{extension}")
    }
}

/// The agent's own resume command for a session, ready to paste into a terminal.
pub fn resume_command(parts: &[String], native_id: &str) -> Option<String> {
    if parts.is_empty() || native_id.is_empty() {
        return None;
    }
    let quote = |part: &str| {
        let plain = !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
        if plain {
            return part.to_owned();
        }
        let mut quoted = String::from("\"");
        for c in part.chars() {
            if "\"\\$`".contains(c) {
                quoted.push('\\');
            }
            quoted.push(c);
        }
        quoted.push('"');
        quoted
    };
    Some(
        parts
            .iter()
            .map(|part| quote(if part == "{id}" { native_id } else { part }))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// The origin of a host address as the web accepts it: HTTPS with no credentials, path, query or
/// fragment, lower-cased and without the default port.
pub fn host_origin(address: &str) -> Option<String> {
    let address = address.trim().to_ascii_lowercase();
    let rest = address.strip_prefix("https://")?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    let invalid = |c: char| matches!(c, '/' | '\\' | '?' | '#' | '@') || c.is_whitespace();
    if authority.is_empty() || authority.starts_with(':') || authority.contains(invalid) {
        return None;
    }
    let authority = authority.strip_suffix(":443").unwrap_or(authority);
    Some(format!("https://{authority}"))
}
#[cfg(test)]
mod resume_tests {
    #[test]
    fn unsafe_ids_are_quoted() {
        let parts = ["codex".to_owned(), "resume".to_owned(), "{id}".to_owned()];
        let command = |id| super::resume_command(&parts, id);
        assert_eq!(command("0199-ab").as_deref(), Some("codex resume 0199-ab"));
        assert_eq!(
            command("a b$c").as_deref(),
            Some("codex resume \"a b\\$c\"")
        );
        assert_eq!(command(""), None);
        assert_eq!(super::resume_command(&[], "x"), None);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_heading_does_not_repeat_the_detail_under_it() {
        let heading = |title, detail| request_heading(title, Some(detail));
        assert_eq!(heading("npm test", " npm test\n"), None);
        assert_eq!(heading("`npm test`", "npm test"), None);
        assert_eq!(
            heading("Run command: npm test", "npm test"),
            Some("Run command")
        );
        assert_eq!(heading("Run `npm test`", "npm test"), Some("Run"));
        assert_eq!(heading("运行命令：npm test", "npm test"), Some("运行命令"));
        assert_eq!(heading("Run tests", "npm test"), Some("Run tests"));
        assert_eq!(heading("Update docs", "s"), Some("Update docs"));
        assert_eq!(
            heading("npm test in ~/app", "npm test"),
            Some("npm test in ~/app")
        );
        assert_eq!(request_heading("Bash", None), Some("Bash"));
        assert_eq!(heading("Bash", ""), Some("Bash"));
    }

    #[test]
    fn one_line_labels_collapse_newlines_and_spaces() {
        assert_eq!(
            one_line("  git commit -m '\n  a\tb'\n"),
            "git commit -m ' a b'"
        );
    }

    #[test]
    fn long_names_split_before_their_extension() {
        for (name, stem, tail) in [
            (
                "OfflineFlashLicenseArchitecture.md",
                "OfflineFlashLicenseArchitec",
                "ture.md",
            ),
            (
                "离线授权架构设计说明文档草稿.md",
                "离线授权架构设计说明",
                "文档草稿.md",
            ),
            ("main.rs", "", "main.rs"),
            (".gitignore", ".gitig", "nore"),
        ] {
            assert_eq!(split_name(name), (stem, tail));
        }
    }

    #[test]
    fn waits_read_as_whole_minutes_or_seconds() {
        let say = |key: &str, vars: &[(&str, &str)]| {
            let values: Vec<_> = vars.iter().map(|(_, value)| *value).collect();
            format!("{key} {}", values.join(" "))
        };
        assert_eq!(wait(30, say), "duration.seconds 30");
        assert_eq!(wait(120, say), "time.minutes 2");
        assert_eq!(wait(90, say), "duration.minutes 1 30");
    }

    #[test]
    fn saved_pictures_keep_an_image_name_and_gain_one_otherwise() {
        assert_eq!(image_file_name(Some("shot.PNG"), "jpg"), "shot.PNG");
        assert_eq!(image_file_name(Some("diagram.v2"), "png"), "diagram.v2.png");
        assert_eq!(image_file_name(None, "webp"), "image.webp");
    }

    #[test]
    fn long_path_prefixes_are_not_shown() {
        assert_eq!(display_path(Some(r"\\?\C:\a")), r"C:\a");
        assert_eq!(display_path(Some("/usr/bin")), "/usr/bin");
        assert_eq!(display_path(None), "");
    }

    #[test]
    fn times_and_sizes_read_as_the_web_writes_them() {
        assert_eq!(relative_time(0, 44_000), RelativeTime::Now);
        assert_eq!(relative_time(0, 90_000), RelativeTime::Minutes(2));
        assert_eq!(relative_time(0, 3 * 3_600_000), RelativeTime::Hours(3));
        assert_eq!(relative_time(0, 10 * 86_400_000), RelativeTime::Weeks(1));
        let in_locale = |locale: &'static str| {
            move |key: &str, vars: &[(&str, &str)]| i18n::translate(locale, key, vars)
        };
        assert_eq!(duration(61_000, in_locale("en")), "1m 1s");
        assert_eq!(duration(123_000, in_locale("zh")), "2 分 3 秒");
        assert_eq!(duration(5_400_000, in_locale("en")), "1h 30m");
        assert_eq!(tokens(1500), "1.5k");
        assert_eq!(tokens(10_000), "10k");
        assert_eq!(tokens(2_000_000), "2M");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(1024 * 1024), "1 MB");
        assert_eq!(countdown(61_000), "1:01");
    }

    #[test]
    fn paths_compare_across_platforms() {
        assert_eq!(path_key(r"D:\Dev\Verre\"), "d:/dev/verre");
        assert_eq!(path_key(r"\\?\D:\Dev"), "d:/dev");
        assert_eq!(path_key("C:"), "c:/");
        assert_eq!(path_key("/home/me/"), "/home/me");
        assert!(same_path(r"C:\a", "c:/A/"));
        assert_eq!(tilde_path(r"C:\Users\Me\x", r"C:\Users\me"), r"~\x");
        assert_eq!(tilde_path("/home/meow", "/home/me"), "/home/meow");
        assert_eq!(relative_to_cwd(r"D:\p\src\a.rs", "d:/p"), "src/a.rs");
        assert_eq!(basename("a/b/"), "b");
        assert_eq!(short_version("codex-cli 0.55.0 (abc)"), "0.55.0");
        assert_eq!(short_version("2.1.0-beta.1"), "2.1.0-beta.1");
        assert_eq!(short_version("unknown"), "unknown");
    }
}

/// Where a session was created, from the agent's own records (`sourceLabel.ts`).
pub fn source_label(
    source: ThreadSource,
    origin: Option<&str>,
    agent_id: &str,
    agent_name: Option<&str>,
    locale: &str,
) -> String {
    let origin = origin.map(str::trim).filter(|origin| !origin.is_empty());
    let known = origin.and_then(|origin| match origin {
        "codex_exec" => Some("codex exec"),
        "codex_cli_rs" => Some("Codex CLI"),
        "codex_vscode" => Some("Codex IDE"),
        "codex_cloud" => Some("Codex Cloud"),
        "claude-desktop" => Some("Claude Desktop"),
        "claude-vscode" => Some("Claude Code IDE"),
        "sdk-cli" => Some("Claude Agent SDK"),
        "agy" => Some("agy"),
        _ => None,
    });
    if let Some(known) = known {
        return known.to_owned();
    }
    let name = agent_name.unwrap_or(agent_id);
    let key = match source {
        ThreadSource::Verre => return "Verre".to_owned(),
        ThreadSource::Exec => {
            return match agent_id {
                "codex" => "codex exec".to_owned(),
                "claude" => "claude -p".to_owned(),
                "antigravity" => "agy -p".to_owned(),
                "devin" => "devin -p".to_owned(),
                other => format!("{other} exec"),
            };
        }
        ThreadSource::Unknown => None,
        ThreadSource::Desktop => Some("source.desktop"),
        ThreadSource::Cli => Some("source.cli"),
        ThreadSource::Ide => Some("source.ide"),
        ThreadSource::Cloud => Some("source.cloud"),
    };
    // An origin written as a name is shown as it is.
    if let Some(origin) =
        origin.filter(|o| o.contains(|c: char| c.is_ascii_uppercase() || c == ' '))
    {
        return origin.to_owned();
    }
    match key {
        Some(key) => format!("{name} {}", i18n::lookup(locale, key)),
        None => name.to_owned(),
    }
}

#[cfg(test)]
mod source_tests {
    use super::*;

    #[test]
    fn names_where_a_session_was_created() {
        let label =
            |source, origin, agent| source_label(source, origin, agent, Some("Codex"), "en");
        assert_eq!(
            label(ThreadSource::Cli, Some("codex_cli_rs"), "codex"),
            "Codex CLI"
        );
        assert_eq!(label(ThreadSource::Verre, None, "codex"), "Verre");
        assert_eq!(label(ThreadSource::Exec, None, "claude"), "claude -p");
        assert_eq!(label(ThreadSource::Exec, None, "kiro"), "kiro exec");
        assert_eq!(
            label(ThreadSource::Ide, Some("My Editor"), "codex"),
            "My Editor"
        );
        assert_eq!(label(ThreadSource::Unknown, Some("x"), "codex"), "Codex");
        assert_eq!(label(ThreadSource::Cli, None, "codex"), "Codex CLI");
    }

    #[test]
    fn a_host_address_is_a_bare_https_origin() {
        let origin = Some("https://host.example:8443".to_owned());
        assert_eq!(host_origin(" https://Host.example:8443/ "), origin);
        assert_eq!(
            host_origin("https://host.example:443"),
            Some("https://host.example".to_owned())
        );
        for refused in [
            "http://host.example",
            "host.example",
            "https://",
            "https://host.example/path",
            "https://me@host.example",
            "https://host.example?x=1",
            "https://host.example#pair=1",
        ] {
            assert_eq!(host_origin(refused), None, "{refused}");
        }
    }
}
