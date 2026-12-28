// A fake ACP agent for looking at the conversation view: a long thread, a thread with tables,
// diffs, code and tool calls, and a prompt that streams slowly. It never touches any file.
//
// Add it as a custom agent: command `node`, args [<this file>, <a working folder>].
import readline from "node:readline";

const cwd = process.argv[2] ?? process.cwd();
const emit = (message) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...message }) + "\n");
const update = (sessionId, value) => emit({ method: "session/update", params: { sessionId, update: value } });
const text = (sessionUpdate, value) => ({ sessionUpdate, content: { type: "text", text: value } });
const user = (value) => text("user_message_chunk", value);
const agent = (value) => text("agent_message_chunk", value);
const thought = (value) => text("agent_thought_chunk", value);
const tool = (toolCallId, kind, title, extra = {}) => ({
  sessionUpdate: "tool_call",
  toolCallId,
  kind,
  title,
  status: "completed",
  ...extra,
});
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const oldCode = `use std::collections::HashMap;

/// Counts words.
fn count(text: &str) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for word in text.split(' ') {
        *counts.entry(word.to_string()).or_insert(0) += 1;
    }
    counts
}
`;
const newCode = `use std::collections::BTreeMap;

/// Counts words, whatever the white space between them is.
fn count(text: &str) -> BTreeMap<&str, usize> {
    let mut counts = BTreeMap::new();
    for word in text.split_whitespace() {
        *counts.entry(word).or_insert(0) += 1;
    }
    counts // ${"a very long trailing comment that needs wrapping or a horizontal scroll ".repeat(2)}
}
`;

const table = `| Name | Count | 说明 | Formula |
| :--- | ----: | :---: | --- |
| \`alpha_beta_gamma\` | 12 | 中文内容不应该一个字一行地换行显示 | =1+1 |
| pipe \\| value | -5 | 第二行 | **bold** |
`;

const rich = [
  user(Array.from({ length: 20 }, (_, i) => `Line ${i + 1} of a long prompt that should be clipped.`).join("\n")),
  thought("**Planning** the change. First I read the file, then I edit it."),
  tool("read-1", "read", "Read src/count.rs", {
    content: [{ type: "content", content: { type: "text", text: oldCode } }],
    rawInput: { path: "src/count.rs" },
    rawOutput: { lines: 11, truncated: false, note: null },
  }),
  tool("edit-1", "edit", "Edit files", {
    content: [
      { type: "diff", path: `${cwd}/src/count.rs`.replaceAll("\\", "/"), oldText: oldCode, newText: newCode },
      { type: "diff", path: `${cwd}/src/new_file.py`.replaceAll("\\", "/"), newText: "def main():\n    return 42\n" },
    ],
  }),
  tool("run-1", "execute", "cargo test", {
    status: "failed",
    content: [{ type: "content", content: { type: "text", text: "error[E0308]: mismatched types\n" } }],
    rawInput: { command: "cargo test" },
    rawOutput: { exit_code: 101 },
  }),
  agent(`Here is the comparison.\n\n${table}\nA fact with a citation.\n\n\`\`\`rust\n${newCode}\`\`\`\n\n- one\n- two\n  - nested`),
  user("Short follow-up with [a link](https://example.com/page)."),
  agent("Done. See `src/count.rs:4` for the function."),
];

const long = Array.from({ length: 80 }, (_, i) => [
  user(`Question ${i + 1}`),
  agent(
    `Answer ${i + 1}.\n\n` +
      `Paragraph with enough words to take a couple of lines in the chat column, number ${i + 1}. `.repeat(2),
  ),
]).flat();

// Formulas, diagrams and charts. The `visualize` marker names files the test itself writes.
const fence = (lang, body) => "```" + lang + "\n" + body + "\n```";
const visual = (path, title) => `\uE200visualize\uE202${JSON.stringify({ path, title })}\uE201`;
const mathText = String.raw`Inline $e^{i\pi}+1=0$ and \(\alpha_1 + \beta_2\); it costs $5 and $10. Sum $\sum_{k=1}^{n} k$ and $\frac{a}{b}$ in a line.

$$
\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}
$$

\[ A = \begin{pmatrix} a & b \\ c & d \end{pmatrix}, \quad \text{中文} \]

| Formula | Value |
| --- | --- |
| $x^2$ | \(y_1\) |

Broken: $\frac{1}{$ stays as typed.

$$
\frac{1}{
$$

$$
f(x) = a_0 + \sum_{n=1}^{\infty} \left( a_n \cos \frac{n \pi x}{L} + b_n \sin \frac{n \pi x}{L} \right) + \sum_{m=1}^{\infty} \left( c_m \cos \frac{m \pi x}{L} + d_m \sin \frac{m \pi x}{L} \right) + g(x) + h(x)
$$
`;
const drawings = [
  user("Show me formulas, diagrams and charts."),
  agent(`${mathText}\n${fence("math", "E = mc^2")}`),
  user("Diagrams"),
  agent(
    [
      fence(
        "mermaid",
        'flowchart LR\n  A[开始 Start] -->|yes| B{Choose}\n  B --> C[(Database)]\n  B -->|no| D[Done]\n  click A "https://evil.example/x"\n  C@{ img: "https://evil.example/i.png", label: "picture" }',
      ),
      fence("mermaid", "sequenceDiagram\n  Alice->>Bob: Hello Bob\n  Bob-->>Alice: Hi\n  Note over Alice,Bob: A note"),
      fence("mermaid", 'pie title Pets\n  "Dogs" : 386\n  "Cats" : 85\n  "Rats" : 15'),
      fence("mermaid", "stateDiagram-v2\n  [*] --> Still\n  Still --> Moving\n  Moving --> [*]"),
      fence("mermaid", "gantt\n  title Plan\n  dateFormat YYYY-MM-DD\n  section A\n  Design :done, a1, 2026-01-01, 20d\n  Build :active, after a1, 30d"),
      fence("mermaid", "flowchart TD\n  A -->"),
    ].join("\n\n"),
  ),
  user("Charts"),
  agent(`A report.\n\n${visual("report.html", "Weekly report")}\n\nAnd one outside.\n\n${visual("../outside.html", "Elsewhere")}`),
];

const sessions = { rich, long, short: [user("Hello"), agent("Hi there.")], drawings };
let created = 0;
const cancelled = new Set();

async function stream(id, sessionId) {
  cancelled.delete(sessionId);
  update(sessionId, thought("**Thinking** about a long answer. "));
  for (let i = 0; i < 40 && !cancelled.has(sessionId); i++) {
    update(sessionId, thought(`Thought line ${i} goes on.\n\n`));
    await sleep(60);
  }
  update(sessionId, { ...tool("live-1", "execute", "sleep 5"), status: "in_progress" });
  await sleep(2500);
  update(sessionId, { sessionUpdate: "tool_call_update", toolCallId: "live-1", status: "completed" });
  for (let i = 0; i < 120 && !cancelled.has(sessionId); i++) {
    update(sessionId, agent(`- streamed item ${i} with a few more words\n`));
    await sleep(120);
  }
  emit({ id, result: { stopReason: cancelled.has(sessionId) ? "cancelled" : "end_turn" } });
}

// Leaves a formula open for a while, then a closed diagram in a message still streaming.
async function draw(id, sessionId) {
  cancelled.delete(sessionId);
  update(sessionId, agent("Streaming a formula $$\\sum_{i=1}^{n} "));
  await sleep(4000);
  update(sessionId, agent("i$$ now closed.\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n$$\nx^"));
  await sleep(6000);
  update(sessionId, agent("2\n$$\n"));
  emit({ id, result: { stopReason: "end_turn" } });
}

for await (const line of readline.createInterface({ input: process.stdin })) {
  const request = JSON.parse(line);
  const { id, method, params } = request;
  if (method === "session/cancel") cancelled.add(params.sessionId);
  if (id === undefined || !method) continue;
  if (method === "initialize") {
    emit({
      id,
      result: {
        protocolVersion: 1,
        agentCapabilities: {
          loadSession: true,
          promptCapabilities: { image: true },
          sessionCapabilities: { list: {}, close: {} },
        },
      },
    });
  } else if (method === "session/list") {
    emit({
      id,
      result: {
        sessions: Object.keys(sessions).map((sessionId, i) => ({
          sessionId,
          cwd,
          title: `Fake ${sessionId} thread`,
          updatedAt: new Date(Date.now() - i * 60_000).toISOString(),
        })),
      },
    });
  } else if (method === "session/load" || method === "session/resume") {
    for (const value of sessions[params.sessionId] ?? []) update(params.sessionId, value);
    emit({ id, result: {} });
  } else if (method === "session/new") {
    emit({ id, result: { sessionId: `new-${++created}` } });
  } else if (method === "session/prompt") {
    const typed = params.prompt?.[0]?.text ?? "";
    if (typed.includes("draw")) draw(id, params.sessionId);
    else stream(id, params.sessionId);
  } else if (method === "session/close") {
    emit({ id, result: {} });
  } else {
    emit({ id, error: { code: -32601, message: "Not supported by the fake agent" } });
  }
}
