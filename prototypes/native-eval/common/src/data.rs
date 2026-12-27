//! Deterministic thread data shared by every prototype.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    Tool,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::User => "You",
            Role::Assistant => "Assistant",
            Role::Tool => "Tool output",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Message {
    pub id: usize,
    pub role: Role,
    pub markdown: String,
}

pub const THREAD_LEN: usize = 2000;
/// Where the 108 KB message sits in the thread, away from the initial viewport.
pub const BIG_INDEX: usize = 1001;
pub const BIG_BYTES: usize = 108 * 1024;
const TOOL_INDEXES: [usize; 6] = [200, 600, 1102, 1400, 1700, 1960];
const SEED: u64 = 0x5645_5252_4521_2026;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a>(&mut self, items: &'a [&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const ZH: &[&str] = &[
    "会话管理器会在空闲时释放进程，下一次发送前再恢复。",
    "这个问题的根因是索引在写入时没有加锁。",
    "我们把渲染放在单独的线程里，避免阻塞输入。",
    "虚拟列表只测量可见的行，其余行用估计高度。",
    "请先确认配置文件的路径，再重启服务。",
    "这里的缓存上限是 64 MB，超过后按最近使用淘汰。",
    "中文与 English 混排时，换行点需要按 Unicode 规则处理。",
    "日志里出现了超时，但请求实际上已经成功。",
    "下面是修改前后的对比，重点看第三列。",
    "如果用户向上滚动，就不要再自动跳到底部。",
];

const EN: &[&str] = &[
    "The session manager releases idle processes and resumes them on demand.",
    "The root cause is a missing lock around the index write.",
    "Rendering runs on its own thread so input never stalls behind layout.",
    "Only visible rows are measured; the rest use an estimated height.",
    "Check the config path first, then restart the service.",
    "The cache is capped at 64 MB and evicts the least recently used entry.",
    "Line breaking follows UAX #14 when CJK and Latin text share a paragraph.",
    "The log shows a timeout, but the request actually succeeded.",
    "Here is the before and after; the third column is the interesting one.",
    "When the reader scrolls up, the view must not jump back to the bottom.",
];

const INLINE: &[&str] = &[
    "**重要**",
    "*note*",
    "`SessionManager`",
    "`cargo test`",
    "[docs](https://example.com/docs)",
    "~~deprecated~~",
    "`~/.verre/index.db`",
    "**must not**",
];

const INLINE_MATH: &[&str] = &[
    "$a^2 + b^2 = c^2$",
    "$E = mc^2$",
    "$\\alpha + \\beta \\le \\gamma$",
    "$O(n \\log n)$",
    "$\\frac{p}{1-p}$",
];

const BLOCK_MATH: &[&str] = &[
    "$$\n\\int_0^1 x^2 \\, dx = \\frac{1}{3}\n$$",
    "$$\n\\sum_{k=1}^{n} k = \\frac{n(n+1)}{2}\n$$",
    "$$\n\\mathbf{A} = \\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}\n$$",
];

const CODE: &[(&str, &str)] = &[
    (
        "rust",
        "pub fn evict(&mut self, limit: usize) -> usize {\n    let mut freed = 0;\n    while self.bytes > limit {\n        let Some(entry) = self.lru.pop_front() else { break };\n        freed += entry.size; // bytes returned to the pool\n        self.bytes -= entry.size;\n    }\n    freed\n}",
    ),
    (
        "typescript",
        "export function pinned(el: HTMLElement): boolean {\n  const gap = el.scrollHeight - el.scrollTop - el.clientHeight;\n  return gap <= 48; // \"at bottom\" threshold\n}",
    ),
    (
        "python",
        "def percentile(values: list[float], p: float) -> float:\n    ordered = sorted(values)\n    index = round((len(ordered) - 1) * p)\n    return ordered[index]  # nearest rank",
    ),
    (
        "bash",
        "set -euo pipefail\nfor f in \"$@\"; do\n  sha256sum \"$f\" | tee -a checksums.txt\ndone",
    ),
    (
        "json",
        "{\n  \"name\": \"verre\",\n  \"limits\": { \"drafts\": 50, \"bytes\": 1048576 },\n  \"enabled\": true\n}",
    ),
    (
        "go",
        "func worker(ch <-chan Job, out chan<- Result) {\n\tfor job := range ch {\n\t\tout <- job.Run()\n\t}\n}",
    ),
    (
        "sql",
        "SELECT thread_id, COUNT(*) AS items\nFROM items\nWHERE kind = 'agent_message'\nGROUP BY thread_id\nORDER BY items DESC\nLIMIT 20;",
    ),
    (
        "diff",
        "@@ -12,3 +12,4 @@\n fn open() {\n-    load_all();\n+    load_page(0);\n+    prefetch(1);\n }",
    ),
];

fn sentence(rng: &mut Rng, zh: bool) -> String {
    let base = if zh { rng.pick(ZH) } else { rng.pick(EN) };
    match rng.below(5) {
        0 => format!("{base} {}", rng.pick(INLINE)),
        1 => format!("{base} {}", rng.pick(INLINE_MATH)),
        _ => base.to_string(),
    }
}

fn paragraph(rng: &mut Rng, zh: bool) -> String {
    let n = 1 + rng.below(4);
    let sep = if zh { "" } else { " " };
    (0..n)
        .map(|_| sentence(rng, zh))
        .collect::<Vec<_>>()
        .join(sep)
}

fn block(rng: &mut Rng) -> String {
    let zh = rng.below(2) == 0;
    match rng.below(10) {
        0 => format!(
            "## {}",
            if zh {
                "性能对比"
            } else {
                "Performance notes"
            }
        ),
        1 => (0..2 + rng.below(4))
            .map(|_| {
                let zh = rng.below(2) == 0;
                format!("- {}", sentence(rng, zh))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        2 => (1..=2 + rng.below(3))
            .map(|i| format!("{i}. {}", sentence(rng, zh)))
            .collect::<Vec<_>>()
            .join("\n"),
        3 => {
            let mut table = String::from("| 项目 | Value | 状态 |\n| --- | ---: | :---: |");
            for i in 0..2 + rng.below(4) {
                table.push_str(&format!(
                    "\n| item-{i} | {} ms | {} |",
                    rng.below(5000),
                    rng.pick(&["通过", "ok", "待定", "fail"])
                ));
            }
            table
        }
        4 | 5 => {
            let (lang, code) = CODE[rng.below(CODE.len())];
            format!("```{lang}\n{code}\n```")
        }
        6 => BLOCK_MATH[rng.below(BLOCK_MATH.len())].to_string(),
        7 => format!("> {}", paragraph(rng, zh)),
        _ => paragraph(rng, zh),
    }
}

fn assistant(rng: &mut Rng) -> String {
    let n = 2 + rng.below(6);
    (0..n).map(|_| block(rng)).collect::<Vec<_>>().join("\n\n")
}

fn user(rng: &mut Rng) -> String {
    let zh = rng.below(2) == 0;
    if rng.below(6) == 0 {
        format!("{}\n\n- {}", sentence(rng, zh), sentence(rng, !zh))
    } else {
        sentence(rng, zh)
    }
}

fn tool_output(rng: &mut Rng, lines: usize) -> String {
    let mut out = String::from("```text\n");
    for i in 0..lines {
        out.push_str(&format!(
            "[{:05}] {} crates/verre-core/src/session/{}.rs:{} took {} µs\n",
            i,
            rng.pick(&["INFO ", "DEBUG", "WARN ", "TRACE"]),
            rng.pick(&["manager", "index", "history", "watch", "linking"]),
            rng.below(2000),
            rng.below(100_000),
        ));
    }
    out.push_str("```");
    out
}

/// Every message ends with its own marker, so a copy can be checked message by
/// message.
pub fn marker(id: usize) -> String {
    format!("(m{id:04})")
}

/// The single 108 KB message, exactly [`BIG_BYTES`] bytes of UTF-8.
pub fn big_message() -> String {
    let mut rng = Rng(SEED ^ 0xB16);
    let mut out = String::from("# 108 KB report\n\n");
    let mut section = 0;
    while out.len() < BIG_BYTES - 2048 {
        section += 1;
        out.push_str(&format!("## Section {section} / 第 {section} 节\n\n"));
        for _ in 0..6 {
            out.push_str(&block(&mut rng));
            out.push_str("\n\n");
        }
    }
    let tail = format!("\n\n{}", marker(BIG_INDEX));
    while out.len() < BIG_BYTES - 120 {
        out.push_str("End matter. ");
    }
    while out.len() < BIG_BYTES - tail.len() {
        out.push('.');
    }
    out + &tail
}

pub fn thread() -> Vec<Message> {
    let mut rng = Rng(SEED);
    (0..THREAD_LEN)
        .map(|id| {
            let (role, mut markdown) = if id == BIG_INDEX {
                (Role::Assistant, big_message())
            } else if TOOL_INDEXES.contains(&id) {
                (Role::Tool, tool_output(&mut rng, 600))
            } else if id % 2 == 0 {
                (Role::User, user(&mut rng))
            } else {
                (Role::Assistant, assistant(&mut rng))
            };
            if id != BIG_INDEX {
                markdown.push_str("\n\n");
                markdown.push_str(&marker(id));
            }
            Message { id, role, markdown }
        })
        .collect()
}

/// The chunks appended to the last message while streaming: 40 per second for
/// 20 seconds, then a few more for the scrolled-up check.
pub fn stream_chunks(count: usize) -> Vec<String> {
    let mut rng = Rng(SEED ^ 0x57E);
    let mut text = String::from("\n\n## Streaming\n\n");
    while text.chars().count() < count * 14 {
        text.push_str(&block(&mut rng));
        text.push_str("\n\n");
    }
    let chars: Vec<char> = text.chars().collect();
    let mut at = 0;
    (0..count)
        .map(|_| {
            let len = (6 + rng.below(16)).min(chars.len() - at);
            let chunk = chars[at..at + len].iter().collect();
            at += len;
            chunk
        })
        .collect()
}

/// The text a selection from the start of `first` to the end of `last` must
/// yield: each message's Markdown source, one blank line apart.
pub fn expected_selection(messages: &[Message], first: usize, last: usize) -> String {
    messages[first..=last]
        .iter()
        .map(|m| m.markdown.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Splits Markdown into its top-level blocks: blank lines outside code and math
/// fences. An app can give each block its own list row.
pub fn blocks(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let (mut code, mut math) = (false, false);
    for line in markdown.split('\n') {
        if line.starts_with("```") {
            code = !code;
        } else if !code && line == "$$" {
            math = !math;
        }
        if line.is_empty() && !code && !math {
            if !current.is_empty() {
                out.push(current.join("\n"));
                current.clear();
            }
            continue;
        }
        current.push(line);
    }
    if !current.is_empty() {
        out.push(current.join("\n"));
    }
    out
}

/// How many of `messages` show in `text`: by their marker, and by their whole
/// source appearing verbatim.
pub fn coverage(messages: &[Message], text: &str) -> serde_json::Value {
    let marked = messages
        .iter()
        .filter(|m| text.contains(&marker(m.id)))
        .count();
    let verbatim = messages
        .iter()
        .filter(|m| text.contains(&m.markdown))
        .count();
    serde_json::json!({
        "messages": messages.len(),
        "withMarker": marked,
        "verbatimSource": verbatim,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_is_deterministic_and_sized() {
        let a = thread();
        assert_eq!(a.len(), THREAD_LEN);
        assert_eq!(a[BIG_INDEX].markdown.len(), BIG_BYTES);
        assert!(a
            .iter()
            .zip(thread())
            .all(|(x, y)| x.markdown == y.markdown));
        assert!(a.iter().all(|m| m.markdown.ends_with(&marker(m.id))));
        assert_eq!(stream_chunks(1000).len(), 1000);
        let with_table: Vec<usize> = a
            .iter()
            .filter(|m| m.markdown.contains("| --- |"))
            .map(|m| m.id)
            .filter(|&id| id >= 1150)
            .take(5)
            .collect();
        println!("tables from 1150: {with_table:?}");
    }

    #[test]
    fn blocks_keep_fences_whole() {
        let parts = blocks("a\n\n```x\n1\n\n2\n```\n\n$$\ny\n$$\nz");
        assert_eq!(parts, ["a", "```x\n1\n\n2\n```", "$$\ny\n$$\nz"]);
    }
}
