//! What the web's `Markdown.tsx`, `math.ts` and `markdownClipboard.ts` add to plain Markdown,
//! for a renderer that only takes Markdown source: single newlines break lines, images are
//! never loaded, file references and citations become links, and tables can be copied.

use std::collections::HashMap;
use std::ops::Range;

use markdown::mdast::Node;

use crate::{
    html, math,
    outline::{self, Tag},
};

/// Scheme of the links that stand for a local file.
const FILE_SCHEME: &str = "verre-ref:";
/// Scheme of the links that stand for a citation.
const CITE_SCHEME: &str = "verre-cite:";

// --- file targets --------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTarget {
    pub path: String,
    pub line: Option<u32>,
}

impl FileTarget {
    fn new(path: &str, line: Option<u32>) -> Self {
        Self {
            path: path.to_owned(),
            line,
        }
    }

    /// `path:line`, as tooltips and menu headers name it.
    pub fn label(&self) -> String {
        match self.line {
            Some(line) => format!("{}:{line}", self.path),
            None => self.path.clone(),
        }
    }
}

fn digits(text: &str) -> usize {
    text.bytes().take_while(u8::is_ascii_digit).count()
}

/// The tail `:N`, `:N:C`, `:N-M` or `#LN[C][-[L]M[C]]`, and its first line.
fn line_suffix(tail: &str) -> Option<u64> {
    let (rest, anchor) = match tail.strip_prefix("#L") {
        Some(rest) => (rest, true),
        None => (tail.strip_prefix(':')?, false),
    };
    let n = digits(rest);
    if n == 0 {
        return None;
    }
    let line = rest[..n].parse().unwrap_or(u64::MAX);
    let mut rest = &rest[n..];
    let number = |rest: &mut &str, prefix: &str| {
        if let Some(after) = rest.strip_prefix(prefix) {
            let n = digits(after);
            if n > 0 {
                *rest = &after[n..];
                return true;
            }
        }
        false
    };
    if anchor {
        number(&mut rest, "C");
        if let Some(after) = rest.strip_prefix('-') {
            let after = after.strip_prefix('L').unwrap_or(after);
            let n = digits(after);
            if n > 0 {
                rest = &after[n..];
                number(&mut rest, "C");
            }
        }
    } else {
        number(&mut rest, ":");
        number(&mut rest, "-");
    }
    rest.is_empty().then_some(line)
}

pub fn split_line(value: &str) -> FileTarget {
    for (at, c) in value.char_indices() {
        if c != ':' && c != '#' {
            continue;
        }
        if let Some(line) = line_suffix(&value[at..]) {
            if at == 0 {
                break;
            }
            let line = u32::try_from(line).ok().filter(|line| *line > 0);
            return FileTarget::new(&value[..at], line);
        }
    }
    FileTarget::new(value, None)
}

fn is_separator(c: char) -> bool {
    c == '/' || c == '\\'
}

fn windows_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && is_separator(bytes[2] as char)
}

fn unc_path(path: &str) -> bool {
    path.strip_prefix("\\\\").is_some_and(|rest| {
        let host: usize = rest
            .find(|c: char| is_separator(c) || c.is_whitespace())
            .unwrap_or(rest.len());
        host > 0 && rest[host..].starts_with(is_separator)
    })
}

fn home_path(path: &str) -> bool {
    path.strip_prefix('~').is_some_and(|rest| {
        rest.strip_prefix(is_separator)
            .is_some_and(|r| !r.is_empty())
    })
}

pub fn is_absolute_path(path: &str) -> bool {
    windows_absolute(path) || unc_path(path) || home_path(path) || path.starts_with('/')
}

const UNIX_ROOTS: [&str; 17] = [
    "Users",
    "home",
    "usr",
    "opt",
    "etc",
    "var",
    "tmp",
    "private",
    "Volumes",
    "mnt",
    "root",
    "srv",
    "Applications",
    "Library",
    "nix",
    "bin",
    "sbin",
];

/// Files conventionally named without an extension.
const PLAIN_FILES: [&str; 17] = [
    "makefile",
    "gnumakefile",
    "dockerfile",
    "containerfile",
    "justfile",
    "rakefile",
    "gemfile",
    "procfile",
    "vagrantfile",
    "brewfile",
    "license",
    "licence",
    "readme",
    "changelog",
    "authors",
    "copying",
    "notice",
];

fn has_extension(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        (1..=12).contains(&ext.len())
            && ext.bytes().all(|b| b.is_ascii_alphanumeric())
            && ext.bytes().any(|b| b.is_ascii_alphabetic())
    })
}

fn is_plain_file(name: &str) -> bool {
    PLAIN_FILES.iter().any(|f| f.eq_ignore_ascii_case(name))
}

fn looks_like_file(name: &str) -> bool {
    has_extension(name) || is_plain_file(name)
}

fn relative_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@.+-()[]".contains(c))
}

fn domain_like(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    if lower.starts_with("www.") {
        return true;
    }
    lower.rsplit_once('.').is_some_and(|(head, tld)| {
        ["com", "org", "net", "io", "dev", "ai", "app", "co", "sh"].contains(&tld)
            && !head.is_empty()
            && head
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    })
}

/// `./` or `../` taken off the front, then split at every separator.
fn segments(path: &str) -> Vec<&str> {
    let rest = ["../", "..\\", "./", ".\\"]
        .iter()
        .find_map(|prefix| path.strip_prefix(prefix))
        .unwrap_or(path);
    rest.split(is_separator).collect()
}

/// A workspace-relative path that is clearly a file.
fn is_relative_file(path: &str) -> bool {
    if !path.contains(is_separator) || path.starts_with(['@', '-', '~']) {
        return false;
    }
    let segments = segments(path);
    segments.iter().all(|s| relative_segment(s))
        && segments.last().is_some_and(|last| looks_like_file(last))
        && !segments.first().is_some_and(|first| domain_like(first))
}

fn scheme_len(value: &str) -> Option<usize> {
    let colon = value.find(':')?;
    let scheme = &value[..colon];
    (scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)))
    .then_some(colon)
}

/// `README.md:3` names a file at the root of the workspace; without the line it could be any word,
/// and `localhost:3000` or `example.com:8080` is a server.
fn root_file_line(raw: &str) -> bool {
    let target = split_line(raw);
    let name = target.path.as_str();
    target.line.is_some()
        && raw[name.len()..].starts_with(':')
        && !name.contains(|c: char| c == ':' || is_separator(c) || c.is_whitespace())
        && looks_like_file(name)
        && (!domain_like(name) || name.to_ascii_lowercase().ends_with(".sh"))
}

/// An inline code span that names a local file or folder.
pub fn code_path(text: &str, has_cwd: bool) -> Option<FileTarget> {
    let raw = text.trim();
    if raw.is_empty()
        || raw.chars().count() > 400
        || raw.contains(['\n', '<', '>', '"', '|', '*', '?', '`', '$'])
        || scheme_len(raw).is_some_and(|colon| raw[colon..].starts_with("://"))
    {
        return None;
    }
    let target = split_line(raw);
    let path = target.path.as_str();
    if windows_absolute(path) || unc_path(path) {
        let flag = path
            .char_indices()
            .any(|(at, c)| c.is_whitespace() && path[at + c.len_utf8()..].starts_with('-'));
        return (path.len() > 3 && !flag).then_some(target);
    }
    if path.contains(char::is_whitespace) {
        return None;
    }
    if home_path(path) {
        return Some(target);
    }
    if path.starts_with('/') {
        let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if parts.len() < 2 {
            return None;
        }
        return (looks_like_file(parts[parts.len() - 1]) || UNIX_ROOTS.contains(&parts[0]))
            .then_some(target);
    }
    (has_cwd && (is_relative_file(path) || is_plain_file(path) || root_file_line(raw)))
        .then_some(target)
}

/// `decodeURIComponent`, keeping the text as written when it is not valid.
pub(crate) fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let pair = bytes
                .get(at + 1..at + 3)
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|hex| u8::from_str_radix(hex, 16).ok());
            let Some(byte) = pair else {
                return value.to_owned();
            };
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| value.to_owned())
}

fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~/:".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// A Markdown link target that points at a local file: a `file://` URL or a scheme-less path.
pub fn link_path(href: &str, has_cwd: bool) -> Option<FileTarget> {
    let raw = href.trim();
    if raw.is_empty() || raw.starts_with('#') || raw.starts_with("//") {
        return None;
    }
    if raw
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        let mut rest = raw[5..].to_owned();
        let mut fragment = String::new();
        if let Some(hash) = rest.find('#') {
            fragment = rest.split_off(hash);
        }
        if let Some(query) = rest.find('?') {
            rest.truncate(query);
        }
        if let Some(after) = rest.strip_prefix("//") {
            let slash = after.find('/').unwrap_or(after.len());
            let (host, tail) = after.split_at(slash);
            rest = if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
                tail.to_owned()
            } else {
                format!("//{host}{tail}")
            };
        }
        let mut path = percent_decode(&rest);
        let drive = path.strip_prefix('/').is_some_and(|p| {
            let b = p.as_bytes();
            b.len() >= 2
                && b[0].is_ascii_alphabetic()
                && b[1] == b':'
                && b.get(2).is_none_or(|c| is_separator(*c as char))
        });
        if drive {
            path = path[1..].replace('/', "\\");
        } else if path.starts_with("//") {
            path = path.replace('/', "\\");
        }
        if path.is_empty() || path == "/" {
            return None;
        }
        let anchored = fragment
            .strip_prefix("#L")
            .is_some_and(|f| f.starts_with(|c: char| c.is_ascii_digit()));
        if anchored {
            path.push_str(&fragment);
        }
        let target = split_line(&path);
        return (!target.path.is_empty()).then_some(target);
    }
    if scheme_len(raw).is_some() && !windows_absolute(raw) && !root_file_line(raw) {
        return None;
    }
    let target = split_line(&percent_decode(raw));
    if is_absolute_path(&target.path) {
        return (target.path.len() > 1).then_some(target);
    }
    if !has_cwd {
        return None;
    }
    let parts = segments(&target.path);
    let last = *parts.last()?;
    let folders = if last.is_empty() {
        &parts[..parts.len() - 1]
    } else {
        &parts[..]
    };
    (looks_like_file(last) || (parts.len() > 1 && folders.iter().all(|s| relative_segment(s))))
        .then_some(target)
}

/// `~` replaced by the home folder.
pub fn resolve_home(path: &str, home: &str) -> String {
    let rest = match path.strip_prefix('~') {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with(is_separator)) => {
            rest
        }
        _ => return path.to_owned(),
    };
    let separator = if home.contains('\\') { "\\" } else { "/" };
    format!(
        "{}{}",
        home.trim_end_matches(is_separator),
        rest.replace(is_separator, separator)
    )
}

/// Whether a file can be previewed or edited rather than only revealed.
pub fn previewable(path: &str) -> bool {
    const NO_PREVIEW: [&str; 15] = [
        "exe", "msi", "dll", "dmg", "appimage", "so", "dylib", "pkg", "deb", "rpm", "iso", "zip",
        "7z", "gz", "tar",
    ];
    path.rsplit_once('.').is_none_or(|(_, ext)| {
        !NO_PREVIEW
            .iter()
            .chain(&["rar"])
            .any(|no| no.eq_ignore_ascii_case(ext))
    })
}

/// A network share, which is only touched from the menu.
pub fn is_network_path(path: &str) -> bool {
    // Windows takes either slash, also one of each.
    path.starts_with(is_separator) && path[1..].starts_with(is_separator)
}

/// The rest of `path` below `folder`.
pub fn within<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let folder = folder.trim_end_matches(is_separator);
    path.strip_prefix(folder)
        .filter(|_| !folder.is_empty())?
        .strip_prefix(is_separator)
        .filter(|rest| !rest.is_empty())
}

/// Where the picture a text names is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picture {
    /// On the web, at this host.
    Web(String),
    File(FileTarget),
    /// In the address itself.
    Data,
    Unknown,
}

impl Picture {
    pub fn of(url: &str, has_cwd: bool) -> Self {
        let url = url.trim();
        let starts = |scheme: &str| {
            url.get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        };
        if starts("data:image/") {
            return Self::Data;
        }
        if starts("http://") || starts("https://") {
            let host = url.split_once("//").map_or("", |(_, rest)| rest);
            let host = host.split(['/', '?', '#']).next().unwrap_or_default();
            return Self::Web(host.rsplit('@').next().unwrap_or_default().to_owned());
        }
        link_path(url, has_cwd).map_or(Self::Unknown, Self::File)
    }

    /// The picture a document names. One on a server other than the document's own is only named.
    pub fn beside(document: &str, url: &str) -> Self {
        match Self::of(url, true) {
            elsewhere @ (Self::Web(_) | Self::Data) => elsewhere,
            _ => crate::outline::picture_path(document, url).map_or(Self::Unknown, |path| {
                Self::File(FileTarget { path, line: None })
            }),
        }
    }
}

// --- links ---------------------------------------------------------------------------------------

/// What clicking a link does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// Opens in the system browser.
    Web,
    File(FileTarget),
    /// Source ids of a citation.
    Citation(String),
    /// A heading of the same text.
    Anchor,
    /// Nothing: another scheme, or a path that cannot be resolved.
    Inert,
}

pub fn link_target(url: &str, has_cwd: bool) -> LinkTarget {
    if let Some(rest) = url.strip_prefix(FILE_SCHEME) {
        let (path, line) = match rest.split_once('#') {
            Some((path, line)) => (path, line.parse().ok()),
            None => (rest, None),
        };
        return LinkTarget::File(FileTarget {
            path: percent_decode(path),
            line,
        });
    }
    if url.starts_with('#') {
        return LinkTarget::Anchor;
    }
    if let Some(sources) = url.strip_prefix(CITE_SCHEME) {
        return LinkTarget::Citation(percent_decode(sources));
    }
    let lower = url.trim().to_ascii_lowercase();
    if ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
    {
        return LinkTarget::Web;
    }
    link_path(url, has_cwd).map_or(LinkTarget::Inert, LinkTarget::File)
}

fn file_url(target: &FileTarget) -> String {
    let line = target.line.map_or(String::new(), |line| format!("#{line}"));
    format!("{FILE_SCHEME}{}{line}", percent_encode(&target.path))
}

// --- display source ------------------------------------------------------------------------------

/// Whether text may link to files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Files {
    /// Text that is not from the user's threads, such as release notes.
    Off,
    /// Absolute paths only.
    Absolute,
    /// Also paths relative to the thread's folder.
    Folder,
    /// A file shown as a document: absolute paths, links and pictures beside it.
    Document,
}

/// Text inside brackets must not start or end a link of its own.
pub(crate) fn escape_label(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '[' | ']' | '\\' | '$') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A code span holding `content`, whatever backticks it has itself.
pub(crate) fn code_span(content: &str) -> String {
    let longest = content.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if content.starts_with(['`', ' ']) || content.ends_with(['`', ' ']) {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{content}{pad}{fence}")
}

pub(crate) fn attribute<'a>(attributes: &'a str, names: &[&str]) -> Option<&'a str> {
    let lower = attributes.to_ascii_lowercase();
    let mut from = 0;
    while from < lower.len() {
        let (at, name) = names
            .iter()
            .filter_map(|name| lower[from..].find(name).map(|at| (from + at, *name)))
            .min_by_key(|(at, name)| (*at, std::cmp::Reverse(name.len())))?;
        from = at + name.len();
        let spaced = at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace();
        let Some(rest) = attributes[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let quote = rest.chars().next()?;
        if spaced && (quote == '"' || quote == '\'') {
            return rest[1..].find(quote).map(|end| &rest[1..1 + end]);
        }
    }
    None
}

pub(crate) fn decode_entities(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// A `<ref_file>` or `<ref_snippet>` tag at the start of `text`, and how long it is.
struct RefTag {
    len: usize,
    path: String,
    line: Option<u32>,
    end: Option<u32>,
}

fn ref_tag(text: &str) -> Option<RefTag> {
    let head = text.get(..13)?.to_ascii_lowercase();
    let kind = if head.starts_with("<ref_file") {
        "file"
    } else if head == "<ref_snippet " || head.starts_with("<ref_snippet") {
        "snippet"
    } else {
        return None;
    };
    let close = text.find('>')?;
    let body = &text[5 + kind.len()..close];
    if body.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') || body.contains('<') {
        return None;
    }
    let mut len = close + 1;
    let closing = format!("</ref_{kind}>");
    if text
        .get(len..len + closing.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(&closing))
    {
        len += closing.len();
    }
    let attributes = body.trim_end_matches('/');
    let path = decode_entities(attribute(attributes, &["file"]).unwrap_or_default());
    let path = path.trim().to_owned();
    if path.is_empty() || path.contains(['\r', '\n', '\0']) {
        return None;
    }
    let (mut line, mut end) = (None, None);
    if let Some(lines) = attribute(attributes, &["lines", "line"]) {
        let lines = lines.trim();
        let (first, last) = match lines.split_once(['-', '–']) {
            Some((first, last)) => (first.trim_end(), Some(last.trim_start())),
            None => (lines, None),
        };
        let numeric = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        let number = |text: &str| numeric(text).then(|| text.parse::<u32>().ok()).flatten();
        if numeric(first) && last.is_none_or(numeric) {
            line = number(first).filter(|n| (1..=1_000_000).contains(n));
            end = last
                .and_then(number)
                .filter(|n| line.is_some_and(|line| *n > line && *n <= 1_000_000));
        }
    }
    Some(RefTag {
        len,
        path,
        line,
        end,
    })
}

fn ref_link(tag: &RefTag, links: Files) -> String {
    let has_cwd = links == Files::Folder;
    let base = tag
        .path
        .trim_end_matches(is_separator)
        .rsplit(is_separator)
        .next()
        .filter(|base| !base.is_empty())
        .unwrap_or(&tag.path);
    let label = match (tag.line, tag.end) {
        (Some(line), Some(end)) => format!("{base}:{line}-{end}"),
        (Some(line), None) => format!("{base}:{line}"),
        _ => base.to_owned(),
    };
    let path = tag.path.as_str();
    let target = if links == Files::Off || path.chars().count() > 400 {
        None
    } else if path
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        link_path(path, has_cwd).map(|mut target| {
            target.line = tag.line.or(target.line);
            target
        })
    } else if scheme_len(path).is_some() && !windows_absolute(path) {
        None
    } else if is_absolute_path(path) {
        (path.len() > 1).then(|| FileTarget::new(path, tag.line))
    } else {
        let escapes = path.split(is_separator).any(|s| s == "..");
        (has_cwd && !escapes).then(|| FileTarget::new(path, tag.line))
    };
    let code = code_span(&label);
    match target {
        Some(target) => format!("[{code}]({})", file_url(&target)),
        None => code,
    }
}

fn run_of(text: &str, mark: char) -> usize {
    text.len() - text.trim_start_matches(mark).len()
}

/// Where a code span opened by `ticks` backticks closes: the next run of exactly that length.
fn closing_ticks(text: &str, ticks: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(found) = text[at..].find('`') {
        let start = at + found;
        let len = run_of(&text[start..], '`');
        if len == ticks {
            return Some(start);
        }
        at = start + len;
    }
    None
}

/// The length of `[…]` starting `text`, with nested brackets, skipping code and escapes.
fn bracketed(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    let mut at = 0;
    while at < text.len() {
        let c = text[at..].chars().next()?;
        if c == '\\' {
            at += 1;
            at += text[at..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if c == '`' {
            let ticks = run_of(&text[at..], '`');
            at += ticks;
            if let Some(end) = closing_ticks(&text[at..], ticks) {
                at += end + ticks;
            }
            continue;
        }
        at += c.len_utf8();
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

/// Where a bare URL stops in the web app: before CJK prose and punctuation, and at
/// characters no address holds.
fn autolink_stop(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || "<>\"`\\{}|".contains(c)
        || matches!(c as u32,
            0x2000..=0x206f | 0x3000..=0x303f | 0xfe10..=0xfe6f | 0xff00..=0xffef
            | 0x2e80..=0x2fdf | 0x3040..=0x30ff | 0x31f0..=0x31ff | 0x3400..=0x4dbf
            | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x3ffff
            | 0x1100..=0x11ff | 0x3130..=0x318f | 0xac00..=0xd7af)
}

/// Takes trailing entities, punctuation and unmatched brackets off a bare URL.
fn trim_url(raw: &str) -> &str {
    let mut url = raw.find(autolink_stop).map_or(raw, |at| &raw[..at]);
    loop {
        let before = url.len();
        let entity = url
            .strip_suffix(';')
            .and_then(|body| body.rfind('&').map(|amp| (body, amp)))
            .filter(|(body, amp)| {
                let name = &body[amp + 1..];
                !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric())
            });
        if let Some((_, amp)) = entity {
            url = &url[..amp];
        }
        url = url.trim_end_matches(['?', '!', '.', ',', ':', ';', '*', '_', '\'', '"', '~']);
        for (open, close) in [('(', ')'), ('[', ']')] {
            let count = |mark: char| url.matches(mark).count();
            if url.ends_with(close) && count(close) > count(open)
                || url.ends_with(open) && count(open) > count(close)
            {
                url = &url[..url.len() - 1];
                break;
            }
        }
        if url.len() == before {
            return url;
        }
    }
}

/// A bare URL that GFM would read further than the web app does, rewritten as a link that
/// ends where the web's does.
fn bare_url(before: &str, rest: &str) -> Option<(usize, String)> {
    let prefix = ["http://", "https://", "www."].into_iter().find(|prefix| {
        rest.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    })?;
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '<')
        .unwrap_or(rest.len());
    let url = trim_url(&rest[..end]);
    // The web reads no `$` math in a URL, so one holding a `$` is kept from the parser whole.
    let dollar = url.contains('$');
    let boundary = before.chars().next_back().is_none_or(|c| {
        c.is_whitespace() || "(*_~".contains(c) || !c.is_ascii() || dollar && "<>\"{}|".contains(c)
    });
    if !boundary || url.len() <= prefix.len() || url.len() == end && !dollar {
        return None;
    }
    // `<url>` is a link already.
    if dollar && before.ends_with('<') && rest[url.len()..].starts_with('>') {
        return Some((url.len(), url.to_owned()));
    }
    let authority = url[prefix.len()..].split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = host.split_once(':').map_or(host, |(host, port)| {
        if port.bytes().all(|b| b.is_ascii_digit()) {
            host
        } else {
            authority
        }
    });
    let labels = host
        .split('.')
        .all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    if !labels || (prefix == "www." && !host.contains('.')) {
        return None;
    }
    let scheme = if prefix == "www." { "http://" } else { "" };
    let mut label = escape_label(url);
    if dollar {
        // GFM would link the label again and show its escapes; a character reference hides the
        // scheme from it.
        let (at, reference) = if prefix == "www." {
            (3, "&#46;")
        } else {
            (label.find(':')?, "&#58;")
        };
        label.replace_range(at..=at, reference);
    }
    Some((url.len(), format!("[{label}](<{scheme}{url}>)")))
}

struct Inline<'a> {
    links: Files,
    agent: bool,
    /// Whether the renderer reads HTML, so that all but the kept tags are escaped.
    tags: bool,
    sources: &'a mut HashMap<String, usize>,
}

impl Inline<'_> {
    /// A `[label](destination)` or `[label][id]` starting `text`: its length and label.
    fn link(text: &str) -> Option<(usize, &str, &str)> {
        let label = bracketed(text, '[', ']')?;
        let rest = &text[label..];
        let tail = if rest.starts_with('(') {
            bracketed(rest, '(', ')')?
        } else if rest.starts_with('[') {
            bracketed(rest, '[', ']')?
        } else {
            return None;
        };
        Some((label + tail, &text[1..label - 1], &rest[1..tail - 1]))
    }

    /// What stands for a picture where none can be drawn: its alt text, or else its address.
    fn image(alt: &str, destination: &str) -> String {
        if !alt.trim().is_empty() {
            return format!("\\[{}\\]", escape_label(alt));
        }
        let url = destination.split_whitespace().next().unwrap_or_default();
        code_span(&format!("[{}]", url.trim_matches(['<', '>'])))
    }

    fn citation(&mut self, text: &str) -> Option<(usize, String)> {
        let body = text.strip_prefix("\u{E200}cite")?;
        let end = body.find('\u{E201}')?;
        let mut parts = body[..end].split('\u{E202}');
        if !parts.next()?.is_empty() {
            return None;
        }
        let sources: Vec<&str> = parts.collect();
        let valid = |source: &&str| {
            source.strip_prefix("turn").is_some_and(|rest| {
                (1..=80).contains(&rest.len())
                    && rest
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            })
        };
        if !(1..=32).contains(&sources.len()) || !sources.iter().all(valid) {
            return None;
        }
        let numbers: Vec<String> = sources
            .iter()
            .map(|source| {
                let next = self.sources.len() + 1;
                self.sources
                    .entry((*source).to_owned())
                    .or_insert(next)
                    .to_string()
            })
            .collect();
        let len = "\u{E200}cite".len() + end + '\u{E201}'.len_utf8();
        let url = format!("{CITE_SCHEME}{}", percent_encode(&sources.join(", ")));
        Some((len, format!("[\\[{}\\]]({url})", numbers.join(", "))))
    }

    /// A visualization is not drawn here yet; its file path stands for it.
    fn visualization(text: &str) -> Option<(usize, String)> {
        let body = text.strip_prefix("\u{E200}visualize\u{E202}")?;
        let end = body.find('\u{E201}')?;
        let data: serde_json::Value = serde_json::from_str(&body[..end]).ok()?;
        let path = data.get("path")?.as_str()?;
        let html = path
            .rsplit_once('.')
            .is_some_and(|(_, e)| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
        if !html || path.chars().any(|c| c < ' ') {
            return None;
        }
        let len = "\u{E200}visualize\u{E202}".len() + end + '\u{E201}'.len_utf8();
        Some((len, code_span(path)))
    }

    /// What a `<` at `at` becomes when tags are read, and how much of the text that takes.
    fn angle(text: &str, at: usize, open: &mut Vec<&'static str>) -> (usize, String) {
        let rest = &text[at..];
        if let Some((len, tag)) = outline::tag(rest) {
            let after = &rest[len..];
            let line = after.split('\n').next().unwrap_or_default();
            let kept = match tag {
                Tag::Break => true,
                Tag::Open(name) => {
                    let end = line.to_ascii_lowercase().find(&format!("</{name}>"));
                    let inside = end.is_some_and(|end| !line[..end].contains('|'));
                    if inside {
                        open.push(name);
                    }
                    inside
                }
                Tag::Close(name) => open.pop_if(|last| *last == name).is_some(),
            };
            if kept {
                // Alone on its line a tag would start a block of HTML.
                let before = text[..at].rsplit('\n').next().unwrap_or_default();
                let alone =
                    line.trim().is_empty() && !before.contains(|c: char| c.is_alphanumeric());
                let apart = if alone { "\u{200b}" } else { "" };
                return (len, format!("{apart}{}", outline::kept(tag)));
            }
        }
        let inner = &rest[1..];
        let end = inner.find(['<', '>', ' ', '\n']).unwrap_or(inner.len());
        let link = inner[end..].starts_with('>')
            && (scheme_len(&inner[..end]).is_some_and(|len| len > 1)
                || inner[..end].contains('@') && !inner.starts_with('/'));
        let html = inner.starts_with(|c: char| c.is_ascii_alphabetic() || "/!?".contains(c));
        (1, if html && !link { "\\<" } else { "<" }.to_owned())
    }

    /// Rewrites one run of prose, adding a hard break at each newline.
    fn prose(&mut self, text: &str, out: &mut String) {
        let cells = cells(text);
        // A formula cannot reach past its table cell.
        let formula = |at: usize| {
            let end = cells
                .iter()
                .find(|cell| cell.contains(&at))
                .map_or(text.len(), |cell| cell.end);
            math::inline_len(&text[..end], at)
        };
        let mut open = Vec::new();
        let mut at = 0;
        while at < text.len() {
            let rest = &text[at..];
            let c = rest.chars().next().unwrap_or_default();
            match c {
                '\\' => {
                    if let Some(len) = formula(at) {
                        push_math(&rest[..len], out);
                        at += len;
                        continue;
                    }
                    let next = rest[1..].chars().next();
                    // A backslash before the newline already breaks the line.
                    if matches!(next, Some('\n' | '\r')) {
                        out.push('\\');
                        at += 1;
                        let newline = if rest[1..].starts_with("\r\n") { 2 } else { 1 };
                        out.push_str(&rest[1..1 + newline]);
                        at += newline;
                        continue;
                    }
                    let len = 1 + next.map_or(0, char::len_utf8);
                    out.push_str(&rest[..len]);
                    at += len;
                    continue;
                }
                // Only the math the web finds may reach the parser as math.
                '$' => {
                    match formula(at) {
                        Some(len) => {
                            push_math(&rest[..len], out);
                            at += len;
                        }
                        None => {
                            out.push_str("\\$");
                            at += 1;
                        }
                    }
                    continue;
                }
                '`' => {
                    let ticks = run_of(rest, '`');
                    let body = &rest[ticks..];
                    let Some(end) = closing_ticks(body, ticks) else {
                        out.push_str(&rest[..ticks]);
                        at += ticks;
                        continue;
                    };
                    let len = ticks + end + ticks;
                    let span = &rest[..len];
                    let found = (self.links != Files::Off)
                        .then(|| code_path(body[..end].trim(), self.links == Files::Folder))
                        .flatten();
                    match found {
                        Some(target) => {
                            out.push_str(&format!("[{span}]({})", file_url(&target)));
                        }
                        None => out.push_str(span),
                    }
                    at += len;
                    continue;
                }
                '!' if rest[1..].starts_with('[') => {
                    if let Some((len, alt, destination)) = Self::link(&rest[1..]) {
                        // The renderer cannot follow `![name][reference]`.
                        if rest[3 + alt.len()..].starts_with('(') {
                            out.push_str(&rest[..1 + len]);
                        } else {
                            out.push_str(&Self::image(alt, destination));
                        }
                        at += 1 + len;
                        continue;
                    }
                }
                '[' => {
                    if let Some((len, label, destination)) = Self::link(rest) {
                        // A linked image keeps the link and names the picture.
                        match label.strip_prefix('!').and_then(Self::link) {
                            Some((_, alt, source)) => {
                                out.push_str(&format!(
                                    "[{}]({destination})",
                                    Self::image(alt, source)
                                ));
                            }
                            None => out.push_str(&rest[..len]),
                        }
                        at += len;
                        continue;
                    }
                }
                'h' | 'H' | 'w' | 'W' => {
                    if let Some((len, link)) = bare_url(&text[..at], rest) {
                        out.push_str(&link);
                        at += len;
                        continue;
                    }
                }
                '<' => {
                    if let Some(tag) = ref_tag(rest) {
                        out.push_str(&ref_link(&tag, self.links));
                        at += tag.len;
                        continue;
                    }
                    if let Some((len, written)) = html::markdown(rest, self.links) {
                        out.push_str(&written);
                        at += len;
                        continue;
                    }
                    if self.tags {
                        let (len, written) = Self::angle(text, at, &mut open);
                        out.push_str(&written);
                        at += len;
                        continue;
                    }
                }
                '\u{E200}' if self.agent => {
                    if let Some((len, link)) =
                        self.citation(rest).or_else(|| Self::visualization(rest))
                    {
                        out.push_str(&link);
                        at += len;
                        continue;
                    }
                }
                '\r' | '\n' => {
                    let newline = if rest.starts_with("\r\n") { 2 } else { 1 };
                    if !out.ends_with("  ") {
                        out.push_str("  ");
                    }
                    out.push_str(&rest[..newline]);
                    at += newline;
                    continue;
                }
                _ => {}
            }
            out.push(c);
            at += c.len_utf8();
        }
    }
}

/// Where the table cells of a run of prose lie, when it may hold a formula.
fn cells(text: &str) -> Vec<Range<usize>> {
    fn walk(node: &Node, out: &mut Vec<Range<usize>>) {
        match node {
            Node::TableCell(cell) => out.extend(
                cell.position
                    .as_ref()
                    .map(|at| at.start.offset..at.end.offset),
            ),
            _ => node
                .children()
                .into_iter()
                .flatten()
                .for_each(|child| walk(child, out)),
        }
    }
    let mut out = Vec::new();
    if text.contains('|') && text.contains(['$', '\\']) {
        if let Some(tree) = outline::parse_with(text, false) {
            walk(&tree, &mut out);
        }
    }
    out
}

/// Adds `raw` as inline math, kept apart from math right before it.
fn push_math(raw: &str, out: &mut String) {
    if out.ends_with('$') && !out.ends_with("\\$") {
        out.push('\u{200b}');
    }
    out.push_str(&math::wrap_inline(raw));
}

/// The fence a line opens or closes, after any indentation.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let line = line.trim_start();
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = run_of(line, mark);
    (len >= 3).then(|| (mark, len, line[len..].trim()))
}

/// The info string of the fence standing for a `visualize` marker.
pub const VISUALIZATION: &str = "\u{E200}visualize";

/// A display formula or a visualization on lines of its own: what to show for it and how much
/// of `text`, which starts with `line`, it takes.
fn block(text: &str, line: &str, agent: bool) -> Option<(String, usize)> {
    if let Some((source, len)) = math::block_len(text) {
        return Some((math::wrap_block(&text[..source]), len));
    }
    let marker = line.trim();
    if !agent || !marker.starts_with(VISUALIZATION) {
        return None;
    }
    let (len, _) = Inline::visualization(marker)?;
    let data = marker[..len]
        .strip_prefix(VISUALIZATION)?
        .strip_prefix('\u{E202}')?
        .strip_suffix('\u{E201}')?;
    (len == marker.len()).then(|| (format!("```{VISUALIZATION}\n{data}\n```\n"), line.len()))
}

/// The Markdown to hand the renderer for `text`. `agent` turns on the marks only agent
/// answers carry. Text appended to `text` keeps the earlier output unchanged in the common
/// case, so a streaming reply is parsed as it grows.
pub fn display(text: &str, agent: bool, files: Files) -> String {
    if outline::mentions_tag(text) {
        // Code this reads differently than the parser does could still hold other HTML, and
        // then none is read.
        let shown = rewrite(text, agent, files, true);
        if outline::parse(&shown).is_some_and(|tree| outline::only_kept(&tree)) {
            return outline::finish(shown);
        }
    }
    outline::finish(rewrite(text, agent, files, false))
}

fn rewrite(text: &str, agent: bool, files: Files, tags: bool) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 16);
    let mut sources = HashMap::new();
    let mut inline = Inline {
        links: files,
        agent,
        tags,
        sources: &mut sources,
    };
    let mut prose_from = 0;
    let mut at = 0;
    let mut open: Option<(char, usize)> = None;
    let mut blank_before = true;
    let mut indented = false;
    // The end of a block taken over several lines.
    let mut taken = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        if start < taken {
            continue;
        }
        let blank = line.trim().is_empty();
        if let Some((mark, len)) = open {
            out.push_str(line);
            if fence(line).is_some_and(|(m, n, info)| m == mark && n >= len && info.is_empty()) {
                open = None;
                prose_from = at;
                blank_before = false;
            }
            continue;
        }
        let code = line.starts_with("    ") || line.starts_with('\t');
        indented = code && !blank && (indented || blank_before);
        let block = (!indented).then(|| block(&text[start..], line, agent));
        if let Some((block, len)) = block.flatten() {
            if prose_from < start {
                inline.prose(&text[prose_from..start], &mut out);
            }
            out.push_str(&block);
            taken = start + len;
            prose_from = taken;
            blank_before = false;
            continue;
        }
        let opening = fence(line).filter(|(mark, _, info)| *mark == '~' || !info.contains('`'));
        if opening.is_some() || indented || blank {
            if prose_from < start {
                inline.prose(&text[prose_from..start], &mut out);
            }
            prose_from = at;
            out.push_str(line);
            open = opening.map(|(mark, len, _)| (mark, len));
        }
        blank_before = blank;
    }
    if open.is_none() && prose_from < text.len() {
        inline.prose(&text[prose_from..], &mut out);
    }
    out
}

// --- tables --------------------------------------------------------------------------------------

/// The most columns a table in `source` has, read off the line of dashes under its header.
pub fn table_columns(source: &str) -> usize {
    source
        .lines()
        .filter_map(|line| {
            let line = line.trim_start_matches(['>', ' ', '\t']).trim_end();
            let dashes = line.contains('|')
                && line.contains('-')
                && line
                    .chars()
                    .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'));
            dashes.then(|| line.trim_matches('|').split('|').count())
        })
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(path: &str, line: Option<u32>) -> FileTarget {
        FileTarget::new(path, line)
    }

    #[test]
    fn a_line_number_marks_a_file_at_the_root() {
        for raw in ["README.md:3", "main.rs:12:4", "Cargo.toml:7-9"] {
            assert!(code_path(raw, true).is_some(), "{raw}");
            assert!(link_path(raw, true).is_some(), "{raw}");
            assert!(code_path(raw, false).is_none(), "{raw}");
        }
        for raw in ["localhost:3000", "example.com:8080", "note:3"] {
            assert!(code_path(raw, true).is_none(), "{raw}");
            assert!(link_path(raw, true).is_none(), "{raw}");
        }
    }

    #[test]
    fn splits_line_suffixes() {
        assert_eq!(split_line("a.rs:3"), target("a.rs", Some(3)));
        assert_eq!(split_line("a.rs:3:9"), target("a.rs", Some(3)));
        assert_eq!(split_line("a.rs:3-9"), target("a.rs", Some(3)));
        assert_eq!(split_line("a.rs#L7-L9"), target("a.rs", Some(7)));
        assert_eq!(split_line("C:\\a.rs"), target("C:\\a.rs", None));
        assert_eq!(split_line(":12"), target(":12", None));
    }

    #[test]
    fn finds_files_named_by_inline_code() {
        for (text, path) in [
            ("src/a.rs", "src/a.rs"),
            ("./src/a.rs:4", "./src/a.rs"),
            ("Makefile", "Makefile"),
            ("C:\\Program Files\\a.txt", "C:\\Program Files\\a.txt"),
            ("/usr/bin", "/usr/bin"),
            ("~/notes/x", "~/notes/x"),
            ("\\\\server\\share\\a", "\\\\server\\share\\a"),
        ] {
            assert_eq!(
                code_path(text, true).map(|t| t.path).as_deref(),
                Some(path),
                "{text}"
            );
        }
        for text in [
            "foo.bar",
            "example.com/a.html",
            "https://x.test/a.rs",
            "a | b",
            "cargo test -p x/y.rs",
            "C:\\tools\\a.exe -v",
            "/help",
            "@scope/pkg.js",
            "src/$x.rs",
        ] {
            assert_eq!(code_path(text, true), None, "{text}");
        }
        assert_eq!(code_path("src/a.rs", false), None);
    }

    #[test]
    fn resolves_link_destinations() {
        assert_eq!(
            link_path("file:///C:/x%20y/a.rs#L5", false),
            Some(target("C:\\x y\\a.rs", Some(5)))
        );
        assert_eq!(
            link_path("file://localhost/home/a.md", false),
            Some(target("/home/a.md", None))
        );
        assert_eq!(link_path("src/a.rs", true), Some(target("src/a.rs", None)));
        assert_eq!(link_path("docs/", true), Some(target("docs/", None)));
        assert_eq!(link_path("src/a.rs", false), None);
        assert_eq!(link_path("javascript:alert(1)", true), None);
        assert_eq!(link_path("#part", true), None);
        assert_eq!(link_target("HTTPS://x.test", true), LinkTarget::Web);
        assert_eq!(link_target("data:text/html,x", true), LinkTarget::Inert);
        assert!(previewable("a.md") && !previewable("a.ZIP"));
        assert_eq!(
            resolve_home("~/a/b", "C:\\Users\\me"),
            "C:\\Users\\me\\a\\b"
        );
    }

    fn shown(text: &str) -> String {
        display(text, true, Files::Folder)
    }

    #[test]
    fn only_the_web_math_reaches_the_parser() {
        assert_eq!(shown(r"$5 and $10, \(x\)"), r"\$5 and \$10, $ \(x\) $");
        assert_eq!(shown("`$x$`"), "`$x$`");
        assert_eq!(shown(r"$a$\(b\)"), "$$ $a$ $$\u{200b}$ \\(b\\) $");
        assert_eq!(
            shown("see\n\\[\na_1\n\\]\nafter"),
            "see  \n$$$\n\\[\na_1\n\\]\n$$$\nafter"
        );
        // Unclosed math stays text while it streams.
        assert_eq!(shown("$$\nx"), "\\$\\$  \nx");
        assert_eq!(shown("    $$x$$\n"), "    $$x$$\n");
    }

    #[test]
    fn visualization_lines_become_their_own_blocks() {
        let marker = "\u{E200}visualize\u{E202}{\"path\":\"a.html\"}\u{E201}";
        assert_eq!(
            display(&format!("x\n{marker}\ny"), true, Files::Off),
            format!("x  \n```{VISUALIZATION}\n{{\"path\":\"a.html\"}}\n```\ny")
        );
        assert!(!display(marker, false, Files::Off).contains("```"));
    }

    #[test]
    fn single_newlines_break_lines_outside_code() {
        assert_eq!(shown("a\nb"), "a  \nb");
        assert_eq!(shown("a\n\nb\n"), "a  \n\nb  \n");
        assert_eq!(shown("```\nx\ny\n```\nz"), "```\nx\ny\n```\nz");
        assert_eq!(shown("    x\n    y\n"), "    x\n    y\n");
        // Growing text keeps what was already produced.
        let first = shown("one\ntwo");
        assert!(shown("one\ntwo\nthree").starts_with(&first));
    }

    #[test]
    fn file_references_become_links() {
        assert_eq!(
            shown("see `src/a.rs:3`."),
            "see [`src/a.rs:3`](verre-ref:src/a.rs#3)."
        );
        let linked = shown("<ref_snippet file=\"C:\\w\\my file.rs\" lines=\"2-8\" />");
        assert_eq!(
            linked,
            "[`my file.rs:2-8`](verre-ref:C:%5Cw%5Cmy%20file.rs#2)"
        );
        let url = linked.split_once("](").unwrap().1.trim_end_matches(')');
        assert_eq!(
            link_target(url, true),
            LinkTarget::File(target("C:\\w\\my file.rs", Some(2)))
        );
        assert_eq!(shown("<ref_file file=\"../x.rs\"/>"), "`x.rs`");
        assert_eq!(
            shown("[`a/b.rs`](https://x.test)"),
            "[`a/b.rs`](https://x.test)"
        );
        assert_eq!(shown("`` a`b ``"), "`` a`b ``");
    }

    #[test]
    fn images_are_left_to_the_view_outside_links() {
        assert_eq!(shown("![a cat](x/c.png)"), "![a cat](x/c.png)");
        assert_eq!(
            shown("![](http://x.test/c.png \"t\")"),
            "![](http://x.test/c.png \"t\")"
        );
        assert_eq!(
            shown("[![logo](http://x.test/l.png)](https://x.test)"),
            "[\\[logo\\]](https://x.test)"
        );
        assert_eq!(shown("![ref][pic]"), "\\[ref\\]");
        assert_eq!(shown("`![x](y)`"), "`![x](y)`");
        // On a line of its own it gets a paragraph of its own, inside the list or quote it is in.
        assert_eq!(shown("a\n![x](y.png)\nb"), "a  \n\n![x](y.png)  \n\nb");
        assert_eq!(
            shown("- a\n  ![x](y.png)\n- b ![z](w.png)"),
            "- a  \n\n  ![x](y.png)  \n- b ![z](w.png)"
        );
        assert_eq!(shown("> a\n> ![x](y.png)"), "> a  \n>\n> ![x](y.png)");
    }

    #[test]
    fn a_picture_is_read_only_from_this_machine() {
        let file = |path: &str| Picture::File(target(path, None));
        for (url, picture) in [
            (
                "https://u@x.test:8/a.png?b",
                Picture::Web("x.test:8".into()),
            ),
            ("data:image/png;base64,AA", Picture::Data),
            ("data:text/html,x", Picture::Unknown),
            ("a/my%20b.png", file("a/my b.png")),
            ("/tmp/a.png", file("/tmp/a.png")),
            ("file:///tmp/a.png", file("/tmp/a.png")),
            ("//x.test/a.png", Picture::Unknown),
            ("ftp://x.test/a.png", Picture::Unknown),
        ] {
            assert_eq!(Picture::of(url, true), picture, "{url}");
        }
        assert_eq!(within("/a/b/c.png", "/a/b/"), Some("c.png"));
        assert_eq!(within("/a/bc.png", "/a/b"), None);
        assert_eq!(within("/a", ""), None);
    }

    #[test]
    fn common_html_reads_as_markdown() {
        assert_eq!(
            shown("see <img src=\"a b.png\" alt='x [y]' width=3>"),
            "see ![x \\[y\\]](<a b.png>)"
        );
        assert_eq!(
            shown("<a href=\"https://x.test/?a&amp;b\">go</a>"),
            "[go](<https://x.test/?a&b>)"
        );
        let blocks = |text: &str| -> Vec<String> {
            let lines = text.lines().map(str::trim_end);
            lines.filter(|l| !l.is_empty()).map(str::to_owned).collect()
        };
        let details = "<details>\n<summary><b>More</b> here</summary>\n\ntext\n\n</details>";
        assert_eq!(blocks(&shown(details)), ["**More here**", "text"]);
        // Without its end a tag is words.
        for text in ["use <summary> for it", "`<details>`", "a <a> b", "<img>"] {
            assert_eq!(shown(text), text);
        }
        assert_eq!(shown("<b>x</b>"), "<b data-verre>x</b>");
        let document = |text| display(text, false, Files::Document);
        let page = "<!-- note -->\n<h1 align=\"center\">T</h1>\n<p align=\"center\">\n<img src=\"a.png\">\n</p>";
        assert_eq!(blocks(&document(page)), ["# T", "![](<a.png>)"]);
        assert_eq!(shown("<!-- note -->"), "<!-- note -->");
        assert_eq!(
            blocks(&document("<h1><img src=\"l.png\"> <b>Name</b></h1>")),
            ["# ![](<l.png>) Name"]
        );
    }

    #[test]
    fn a_document_reads_no_picture_from_another_server() {
        let of = |url| Picture::beside("C:/docs/a.md", url);
        assert_eq!(of("https://x.test/a.svg"), Picture::Web("x.test".into()));
        assert_eq!(of("data:image/png;base64,AA=="), Picture::Data);
        for url in [
            "%5C%5Cevil%5Cs%5Cx.png",
            "\\\\evil\\s\\x.png",
            "/\\evil/s/x.png",
        ] {
            assert_eq!(of(url), Picture::Unknown, "{url}");
        }
        assert!(matches!(of("img/a.png"), Picture::File(file) if file.path == "C:/docs/img/a.png"));
        assert!(is_network_path("/\\evil\\s\\a.png"));
        assert!(!is_network_path("/a/b"));
    }

    #[test]
    fn citations_are_numbered_by_first_appearance() {
        let mark = |sources: &str| format!("\u{E200}cite\u{E202}{sources}\u{E201}");
        let text = format!("a{} b{}", mark("turn1\u{E202}turn2"), mark("turn1"));
        assert_eq!(
            shown(&text),
            "a[\\[1, 2\\]](verre-cite:turn1%2C%20turn2) b[\\[1\\]](verre-cite:turn1)"
        );
        assert_eq!(display(&mark("turn1"), false, Files::Folder), mark("turn1"));
        assert_eq!(display("`/a/b.rs`", false, Files::Off), "`/a/b.rs`");
    }

    #[test]
    fn bare_urls_end_before_cjk_and_unmatched_brackets() {
        assert_eq!(
            shown("www.example.org/路径。"),
            "[www.example.org/](<http://www.example.org/>)路径。"
        );
        assert_eq!(
            shown("(see https://x.test/a_(b))."),
            "(see [https://x.test/a\\_(b)](<https://x.test/a_(b)>)).".replace("\\_", "_")
        );
        assert_eq!(shown("https://x.test/a"), "https://x.test/a");
        assert_eq!(shown("[w](https://x.test/路)"), "[w](https://x.test/路)");
    }

    #[test]
    fn dollars_in_a_table_or_a_bare_url_do_not_break_them() {
        assert_eq!(
            shown("| a | b |\n|---|---|\n| $u | v$ |"),
            "| a | b |  \n|---|---|  \n| \\$u | v\\$ |"
        );
        assert_eq!(
            shown("see http://x.test/$a$ now"),
            "see [http&#58;//x.test/\\$a\\$](<http://x.test/$a$>) now"
        );
        assert_eq!(
            shown("\"www.x.test/$a$\""),
            "\"[www&#46;x.test/\\$a\\$](<http://www.x.test/$a$>)\""
        );
        assert_eq!(shown("<http://x.test/$a$>"), "<http://x.test/$a$>");
    }

    #[test]
    fn counts_the_columns_of_the_widest_table() {
        assert_eq!(table_columns("a | b\n--- a rule ---\n---\n"), 0);
        assert_eq!(table_columns("| a | b |\n|---|:-:|\n| 1 | 2 |"), 2);
        assert_eq!(table_columns("> a | b | c\n> --- | --- | ---"), 3);
        let wide = format!("{}\n{}|", "| h ".repeat(8), "| --- ".repeat(8));
        assert_eq!(table_columns(&format!("|a|b|\n|-|-|\n\n{wide}")), 8);
    }
}
