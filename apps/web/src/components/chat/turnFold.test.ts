import { describe, expect, it } from "vitest";
import type { MessagePhase } from "~/api/bindings/MessagePhase";
import type { Item, ItemOf } from "~/api/types";
import { answersByTurn, buildSegments, displayColumns, isNarration, type Segment, type TurnTail } from "./turnFold";

let ordinal = 0;

function base(id: string, turnId: string | null = "t1") {
  ordinal += 1;
  return { id, ordinal, ts: null, turnId };
}

const prompt = (id: string, turnId: string | null = "t1"): Item => ({ ...base(id, turnId), type: "user_message", content: [{ type: "text", text: "go" }] });
const reply = (id: string, text: string, phase?: MessagePhase, turnId = "t1"): Item => ({
  ...base(id, turnId),
  type: "agent_message",
  text,
  streaming: false,
  ...(phase ? { phase } : {}),
});
const thought = (id: string): Item => ({ ...base(id), type: "reasoning", text: "Thinking it over.", streaming: false });
const call = (id: string, over: Partial<ItemOf<"tool_call">> = {}, turnId = "t1"): Item => ({
  ...base(id, turnId),
  type: "tool_call",
  callId: id,
  kind: "execute",
  name: null,
  title: `run ${id}`,
  status: "completed",
  input: null,
  output: null,
  content: [],
  locations: [],
  childThreadIds: [],
  ...over,
});
const end = (id: string, stopReason: ItemOf<"turn_end">["stopReason"] = "end_turn", turnId = "t1"): Item => ({
  ...base(id, turnId),
  type: "turn_end",
  stopReason,
  usage: null,
  durationMs: 123_000,
});

const LONG =
  "I traced the problem to the sidebar. The project folder suffix uses its own font size, so its baseline does not match the name. " +
  "The pinned quick chat row also squeezes its title behind the time label, which is why only two characters remain.";
const SUBSTANTIAL = `Here is what I found so far.\n\nThe config loader ignores the override when the file is missing.`;

function build(items: Item[], tail: TurnTail = "settled", expanded: string[] = []) {
  return buildSegments(items, tail, new Set(expanded));
}

/** Rows as short tags: `id`, `~id` muted, `[a b]` steps, `[a b]/5` capped steps, `fold(a b)`. */
function shape(segments: Segment[]) {
  return segments.map((entry) => {
    if (entry.kind === "item") return `${entry.muted ? "~" : ""}${entry.item.id}`;
    const ids = entry.items.map((item) => item.id).join(" ");
    if (entry.kind === "fold") return `fold(${ids})`;
    return `[${ids}]${entry.limit === null ? "" : `/${entry.limit}`}`;
  });
}

function userCase() {
  return [
    prompt("u"),
    reply("A", SUBSTANTIAL),
    ...["c1", "c2", "c3", "c4"].map((id) => call(id)),
    call("r1", { kind: "read" }),
    call("r2", { kind: "read", status: "failed" }),
    call("e1", { kind: "edit" }),
    call("w1", { kind: "fetch" }),
    reply("B", "All done."),
    end("end"),
  ];
}

describe("narration", () => {
  it("counts CJK and fullwidth characters as two columns", () => {
    expect(displayColumns("abc")).toBe(3);
    expect(displayColumns("中文，测试。")).toBe(12);
    expect(displayColumns("한글カナ")).toBe(8);
  });

  it("is short prose in English and Chinese", () => {
    expect(isNarration("I'll check the configuration first, then run the tests.")).toBe(true);
    expect(isNarration("我先看一下配置文件，然后运行测试。")).toBe(true);
    expect(isNarration(LONG)).toBe(false);
    expect(isNarration("测".repeat(100))).toBe(true);
    expect(isNarration("测".repeat(101))).toBe(false);
    expect(isNarration("a".repeat(200))).toBe(true);
    expect(isNarration("a".repeat(201))).toBe(false);
  });

  it.each([
    ["a heading", "## Plan"],
    ["a list", "Next:\n- read the file"],
    ["a numbered list", "1. read the file"],
    ["a table", "| a | b |\n|---|---|"],
    ["a table without outer pipes", "a | b\n--- | ---"],
    ["a code block", "Run this:\n```sh\nls\n```"],
    ["a quote", "> from the log"],
    ["two paragraphs", "First.\n\nSecond."],
    ["two Chinese paragraphs", "先说结论。\n\n再说原因。"],
  ])("never covers %s", (_, text) => {
    expect(isNarration(text)).toBe(false);
  });
});

describe("finished turns", () => {
  it("keeps a substantial reply before eight tool calls and folds only the steps", () => {
    const { segments, hidden } = build(userCase());
    expect(shape(segments)).toEqual(["u", "~A", "fold(c1 c2 c3 c4 r1 r2 e1 w1)", "B", "end"]);
    expect([...hidden]).not.toContain("A");
    const fold = segments.find((entry) => entry.kind === "fold");
    expect(fold?.kind === "fold" && fold.summary).toEqual({ durationMs: 123_000, steps: 8, notes: 0, failed: 1 });
  });

  it("keeps a short final_answer or partial_answer before later work", () => {
    for (const phase of ["final_answer", "partial_answer"] as const) {
      const { segments } = build([prompt("u"), reply("A", "Found it.", phase), call("c1"), call("c2"), reply("B", "Done."), end("end")]);
      expect(shape(segments)).toEqual(["u", "A", "fold(c1 c2)", "B", "end"]);
    }
  });

  it("folds short narration between steps as notes, in English and Chinese", () => {
    const items = [
      prompt("u"),
      reply("n1", "Let me look at the config."),
      thought("r"),
      call("c1"),
      reply("n2", "接下来运行测试。"),
      call("c2"),
      reply("B", "Done."),
      end("end"),
    ];
    const { segments } = build(items);
    expect(shape(segments)).toEqual(["u", "fold(n1 r c1 n2 c2)", "B", "end"]);
    const fold = segments[1]!;
    expect(fold.kind === "fold" && fold.summary).toMatchObject({ steps: 3, notes: 2 });
  });

  it("folds commentary however long but never the last reply", () => {
    const { segments } = build([prompt("u"), reply("n", LONG, "commentary"), call("c1"), reply("B", "Checking.", "commentary"), end("end")]);
    expect(shape(segments)).toEqual(["u", "fold(n c1)", "B", "end"]);
  });

  it("keeps an unphased reply that no work follows", () => {
    const { segments } = build([prompt("u"), call("c1"), call("c2"), reply("A", "One."), reply("B", "Two."), end("end")]);
    expect(shape(segments)).toEqual(["u", "fold(c1 c2)", "A", "B", "end"]);
  });

  it("shows an opened fold in its original order with muted notes", () => {
    const items = [prompt("u"), call("c1"), reply("A", SUBSTANTIAL), reply("n", "Then the tests."), call("c2"), reply("B", "Done."), end("end")];
    expect(shape(build(items).segments)).toEqual(["u", "fold(c1 n c2)", "~A", "B", "end"]);
    expect(shape(build(items, "settled", ["fold:c2"]).segments)).toEqual(["u", "fold(c1 n c2)", "[c1]", "~A", "~n", "[c2]", "B", "end"]);
    expect([...build(items, "settled", ["fold:c2"]).hidden]).toEqual(["c1", "n", "c2"]);
  });

  it("leaves a lone step, child threads and warnings in place", () => {
    expect(shape(build([prompt("u"), call("c1"), reply("B", "Done."), end("end")]).segments)).toEqual(["u", "[c1]", "B", "end"]);
    const items = [
      prompt("u"),
      call("c1"),
      call("child", { childThreadIds: ["codex:child"] }),
      { ...base("warn"), type: "notice", level: "warning", text: "Careful", detail: null } as Item,
      call("c2"),
      reply("B", "Done."),
      end("end"),
    ];
    expect(shape(build(items).segments)).toEqual(["u", "fold(c1 c2)", "child", "warn", "B", "end"]);
  });

  it("folds a history turn that closed without a turn end", () => {
    const items = [prompt("u"), call("c1"), call("c2"), reply("B", "Done."), prompt("u2", "t2"), reply("C", "Sure.", undefined, "t2")];
    expect(shape(build(items).segments)).toEqual(["u", "fold(c1 c2)", "B", "u2", "C"]);
    expect(shape(build(items.slice(0, 4)).segments)).toEqual(["u", "fold(c1 c2)", "B"]);
    expect(shape(build(items.slice(0, 4), "error").segments)).toEqual(["u", "[c1 c2]", "B"]);
  });
});

describe("turns that stay open", () => {
  it.each(["cancelled", "error", "max_tokens", "refusal"] as const)("never folds a %s turn", (reason) => {
    const items = [prompt("u"), reply("n", "Let me look."), ...["c1", "c2", "c3", "c4", "c5", "c6", "c7"].map((id) => call(id)), end("end", reason)];
    const { segments, hidden } = build(items);
    expect(shape(segments)).toEqual(["u", "~n", "[c1 c2 c3 c4 c5 c6 c7]", "end"]);
    expect(hidden.size).toBe(0);
  });

  it("keeps every step of a running turn and offers the latest five", () => {
    const items = [prompt("u"), reply("n", "Let me look."), ...["c1", "c2", "c3", "c4", "c5", "c6"].map((id) => call(id))];
    const { segments, hidden } = build(items, "running");
    expect(shape(segments)).toEqual(["u", "~n", "[c1 c2 c3 c4 c5 c6]/5"]);
    expect(hidden.size).toBe(0);
  });

  it("folds earlier turns while the latest runs", () => {
    const items = [prompt("u"), call("c1"), call("c2"), reply("B", "Done."), end("end"), prompt("u2", "t2"), call("d1", {}, "t2")];
    expect(shape(build(items, "running").segments)).toEqual(["u", "fold(c1 c2)", "B", "end", "u2", "[d1]/5"]);
  });

  it("keeps the turn open around a steer whose turn is not yet known", () => {
    const items = [prompt("u"), call("c1"), call("c2"), prompt("steer", null), call("c3", {}, "t1")];
    expect(shape(build(items, "running").segments)).toEqual(["u", "[c1 c2]/5", "steer", "[c3]/5"]);
  });

  it("folds the work after each steer below that steer", () => {
    const items = [
      prompt("u"),
      call("c1"),
      call("c2", { status: "failed" }),
      prompt("s1"),
      prompt("s2"),
      reply("n", "Checking that too."),
      call("c3"),
      call("c4"),
      prompt("s3"),
      call("c5"),
      reply("B", "Done."),
      end("end"),
    ];
    const { segments, hidden } = build(items);
    expect(shape(segments)).toEqual(["u", "fold(c1 c2)", "s1", "s2", "fold(n c3 c4)", "s3", "[c5]", "B", "end"]);
    expect([...hidden]).toEqual(["c1", "c2", "n", "c3", "c4"]);
    const summaries = segments.flatMap((entry) => (entry.kind === "fold" ? [entry.summary] : []));
    expect(summaries).toEqual([
      { durationMs: 123_000, steps: 2, notes: 0, failed: 1 },
      { durationMs: null, steps: 2, notes: 1, failed: 0 },
    ]);
    expect(shape(build(items, "settled", ["fold:c4"]).segments)).toEqual([
      "u",
      "fold(c1 c2)",
      "s1",
      "s2",
      "fold(n c3 c4)",
      "~n",
      "[c3 c4]",
      "s3",
      "[c5]",
      "B",
      "end",
    ]);
  });

  it("waits for a history turn without an end to settle", () => {
    const items = [prompt("u"), call("c1", { status: "in_progress" }), call("c2"), reply("B", "Done.")];
    expect(shape(build(items).segments)).toEqual(["u", "[c1 c2]", "B"]);
  });
});

describe("turn copy", () => {
  it("includes every reply left on screen, in order", () => {
    const items = userCase();
    const { hidden } = build(items);
    expect(answersByTurn(items, false, hidden).ends.get("end")).toBe(`${SUBSTANTIAL}\n\nAll done.`);
    const folded = [prompt("u"), reply("n", "Let me look."), call("c1"), reply("B", "Done.")];
    expect([...answersByTurn(folded, false, build(folded).hidden).fallbacks]).toEqual([["B", "Done."]]);
  });
});
