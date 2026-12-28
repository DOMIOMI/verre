// Writes one long, deterministic Claude Code transcript into an isolated CLAUDE_CONFIG_DIR, so every
// build opens the same conversation and no real history is read.
//
//   node gen-history.mjs <claude config dir> <project dir> [turns]
import { mkdirSync, writeFileSync, utimesSync } from "node:fs";
import { join } from "node:path";

const [configDir, projectDir, turnsArgument] = process.argv.slice(2);
const turns = Number(turnsArgument ?? 500);
const sessionId = "be7c4a10-0000-4000-8000-000000000001";
let seed = 42;
const random = (n) => (seed = (seed * 48271) % 2147483647) % n;
const words =
  "cache index frame window render session agent history buffer layout thread scroll parser token stream lock queue value result error build release measure memory startup process handle".split(
    " ",
  );
const sentence = () => {
  const text = Array.from({ length: 8 + random(14) }, () => words[random(words.length)]).join(" ");
  return text[0].toUpperCase() + text.slice(1) + ".";
};
const paragraph = () => Array.from({ length: 2 + random(3) }, sentence).join(" ");
const code = (i) =>
  `\`\`\`rust\n/// Step ${i}.\npub fn step_${i}(items: &[u32]) -> u32 {\n    let mut total = 0;\n    for (index, item) in items.iter().enumerate() {\n        if index % ${2 + random(5)} == 0 {\n            total += item * ${random(90)};\n        }\n    }\n    total\n}\n\`\`\``;
const table = () =>
  "| build | open ms | memory |\n|---|---|---|\n" +
  Array.from({ length: 4 }, (_, i) => `| ${words[i]} | ${random(900)} | ${random(300)} MB |`).join("\n");

const rows = [];
let parent = null;
// Ends about an hour ago: an old conversation is folded away in the sidebar.
let clock = Date.now() - 3_600_000 - turns * 20_000;
let number = 0;
const push = (type, message) => {
  const uuid = `be7c4a10-0000-4000-9000-${String(++number).padStart(12, "0")}`;
  clock += 2000;
  rows.push({
    parentUuid: parent,
    isSidechain: false,
    userType: "external",
    entrypoint: "cli",
    cwd: projectDir,
    sessionId,
    version: "2.1.0",
    type,
    message,
    uuid,
    timestamp: new Date(clock).toISOString(),
  });
  parent = uuid;
};
const assistant = (content, stop) =>
  push("assistant", {
    id: `msg_bench_${number}`,
    type: "message",
    role: "assistant",
    model: "claude-sonnet-4-5",
    content,
    stop_reason: stop,
    usage: { input_tokens: 1200, output_tokens: 400 },
  });
const call = (name, input, output) => {
  const id = `toolu_bench_${number}`;
  assistant([{ type: "tool_use", id, name, input }], "tool_use");
  push("user", { role: "user", content: [{ type: "tool_result", tool_use_id: id, content: output }] });
};

for (let i = 1; i <= turns; i++) {
  push("user", { role: "user", content: `Turn ${i}: ${sentence()} ${sentence()}` });
  assistant([{ type: "text", text: `Looking at step ${i}. ${sentence()}` }], null);
  const file = join(projectDir, `src/module_${i % 37}.rs`);
  call("Read", { file_path: file }, Array.from({ length: 20 }, (_, n) => `${n + 1}\t${sentence()}`).join("\n"));
  call(
    "Edit",
    { file_path: file, old_string: `let total = ${i};\nreturn total;`, new_string: `let total = ${i} + 1;\nlog(total);\nreturn total;` },
    "The file has been updated.",
  );
  call("Bash", { command: `cargo test step_${i}`, description: "Run the step test" }, Array.from({ length: 30 }, (_, n) => `test case_${n} ... ok`).join("\n"));
  const parts = [`## Step ${i}`, paragraph(), `- ${sentence()}\n- ${sentence()}\n- \`step_${i}\` ${sentence()}`];
  if (i % 2 === 0) parts.push(code(i));
  if (i % 5 === 0) parts.push(table());
  parts.push(paragraph());
  assistant([{ type: "text", text: parts.join("\n\n") }], "end_turn");
}
rows.push({ type: "custom-title", customTitle: "Bench long conversation", sessionId });

const folder = join(configDir, "projects", projectDir.replace(/[^a-zA-Z0-9]/g, "-"));
mkdirSync(folder, { recursive: true });
const file = join(folder, `${sessionId}.jsonl`);
const text = rows.map((row) => JSON.stringify(row)).join("\n") + "\n";
writeFileSync(file, text);
// The file is as old as its last row.
utimesSync(file, new Date(clock), new Date(clock));
console.log(JSON.stringify({ rows: rows.length, turns, bytes: Buffer.byteLength(text) }));
