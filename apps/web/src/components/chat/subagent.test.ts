import { describe, expect, it } from "vitest";
import type { ItemOf } from "~/api/types";
import { bodyOf, keepBody, omittedBody, subagentActivity, subagentItems } from "./subagent";
import { diffLines, diffRows, diffStats } from "./diffLines";

function call(output: unknown): ItemOf<"tool_call"> {
  return {
    type: "tool_call", id: "call", ordinal: 7, ts: 1, turnId: "turn", callId: "call", kind: "agent", name: "Agent",
    title: "Review", status: "in_progress", input: null, output, content: [], locations: [], childThreadIds: [],
  } as ItemOf<"tool_call">;
}

const SQL_COMMENTS =
  "diff --git a/f b/f\nindex 1..2 100644\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n--- old note\n+-- new note\n ctx\n@@ -9 +9 @@\n--- i;\n+++ i;\n";

describe("subagentItems", () => {
  it("reads nested steps at the call's ordinal", () => {
    const steps = subagentItems(call({
      result: null,
      subagentItems: [
        { id: "a", ts: 2, turnId: null, kind: { type: "agent_message", text: "Looking\nmore", streaming: false } },
        { id: "b", ts: 3, turnId: null, kind: { type: "turn_end", stopReason: "end_turn", usage: null, durationMs: null } },
      ],
    }))!;
    expect(steps).toHaveLength(1);
    expect(steps[0]).toMatchObject({ id: "a", ordinal: 7, type: "agent_message", text: "Looking\nmore" });
    expect(subagentActivity(call(null), steps)).toBe("Looking");
  });

  it("settles open steps once the call has ended and drops malformed ones", () => {
    const open = { id: "a", ts: 2, turnId: null, kind: { type: "tool_call", status: "in_progress", title: "Run" } };
    const stopped = { ...call({ subagentItems: [null, {}, { id: "x", kind: null }, open] }), status: "cancelled" as const };
    expect(subagentItems(stopped)).toMatchObject([{ id: "a", ordinal: -1 }]);
    expect(subagentItems(call({ subagentItems: [{ id: "p", kind: { type: "user_message", content: [] } }] }))).toEqual([]);
  });

  it("ignores calls without nested steps", () => {
    for (const output of [null, "text", [], {}, { subagentItems: [] }, { subagentItems: "x" }]) {
      expect(subagentItems(call(output))).toBeNull();
    }
    expect(subagentActivity(call(null), [])).toBe("");
  });
});

describe("a call whose body stayed behind", () => {
  const collapsed = (subagent: boolean) =>
    ({
      ...call(null),
      status: "failed",
      content: [{ type: "omitted", files: [{ path: "a.ts", additions: 2, deletions: 1 }, { path: "b.ts", additions: 3, deletions: 0 }], exitCode: 101, subagent }],
    }) as ItemOf<"tool_call">;

  it("still tells the row its changes and subagent", () => {
    expect(diffStats(collapsed(false).content)).toEqual({ additions: 5, deletions: 1 });
    expect(subagentItems(collapsed(true))).toEqual([]);
    expect(subagentItems(collapsed(false))).toBeNull();
    expect(omittedBody(collapsed(false))).not.toBeNull();
    expect(omittedBody(call(null))).toBeNull();
  });

  it("keeps the last body behind a newer summary", () => {
    const step = { id: "a", kind: { type: "tool_call", title: "old step" } };
    const read = { ...call({ subagentItems: [step] }), content: [{ type: "diff", path: "a.ts", oldText: null, newText: "x", unified: null }] } as ItemOf<"tool_call">;
    const summary = collapsed(true).content[0] as Extract<ItemOf<"tool_call">["content"][number], { type: "omitted" }>;
    const newer = { ...collapsed(true), content: [{ ...summary, activity: "new step" }] } as ItemOf<"tool_call">;
    const kept = keepBody(keepBody(newer, read), keepBody(newer, read)) as ItemOf<"tool_call">;
    expect(kept.status).toBe("failed");
    expect(bodyOf(kept)).toEqual(read.content);
    expect(diffStats(kept.content)).toEqual({ additions: 5, deletions: 1 });
    expect(subagentItems(kept)).toMatchObject([{ title: "old step" }]);
    expect(subagentActivity(kept, subagentItems(kept)!)).toBe("new step");
    expect(keepBody(read, newer)).toBe(read);
  });

  it("shows changed lines that look like file headers", () => {
    const lines = diffLines({ type: "diff", path: "f", oldText: null, newText: null, unified: SQL_COMMENTS });
    expect(lines.filter((line) => line.kind === "add" || line.kind === "del")).toEqual([
      { kind: "del", text: "-- old note", number: 1 },
      { kind: "add", text: "-- new note", number: 1 },
      { kind: "del", text: "-- i;", number: 9 },
      { kind: "add", text: "++ i;", number: 9 },
    ]);
    expect(lines.filter((line) => line.kind === "hunk")).toHaveLength(2);
  });

  it("counts lines the way the core does", () => {
    const stats = (oldText: string | null, newText: string | null, unified: string | null = null) =>
      Object.values(diffStats([{ type: "diff", path: "f", oldText, newText, unified }]));
    expect(stats("a\nb\nc", "a\nx\nc\nd")).toEqual([2, 1]);
    expect(stats("a\nb\nc\nd", "b\nd\na\nc")).toEqual([2, 2]);
    expect(stats(null, "one\ntwo")).toEqual([2, 0]);
    expect(stats("old", "", "+x\ny")).toEqual([2, 0]);
    expect(stats(null, null, "--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n ctx\n-old\n+new\n+more")).toEqual([2, 1]);
    expect(stats(null, null, SQL_COMMENTS)).toEqual([2, 2]);
    const long = "line\n".repeat(2500);
    expect(stats(long, long)).toEqual([0, 0]);
    expect(stats(null, "# hi\n")).toEqual([1, 0]);
    expect(stats(null, "")).toEqual([0, 0]);
    expect(stats("a\nb", "a\nb\n")).toEqual([1, 1]);
    const oldLarge = Array.from({ length: 1500 }, (_, i) => `line ${i}`);
    const newLarge = oldLarge.flatMap((line, i) => (i % 7 === 0 ? [`${line} changed`, `extra ${i}`] : [line]));
    const block = { type: "diff" as const, path: "f", oldText: oldLarge.join("\n"), newText: newLarge.join("\n"), unified: null };
    const rendered = diffLines(block);
    const expected = {
      additions: rendered.filter((l) => l.kind === "add").length,
      deletions: rendered.filter((l) => l.kind === "del").length,
    };
    expect(diffStats([block])).toEqual(expected);
    expect(diffStats([block])).toEqual(expected);
  });

  it("finds a small change in a long file and folds the rest", () => {
    const old = Array.from({ length: 9000 }, (_, n) => `line ${n}`);
    const next = old.with(700, "changed").toSpliced(8000, 0, "added").toSpliced(30, 1);
    const lines = diffLines({ type: "diff", path: "f", oldText: `${old.join("\n")}\n`, newText: `${next.join("\n")}\n`, unified: null });
    expect(lines.filter((line) => line.kind !== "add").map((line) => line.text)).toEqual(old);
    expect(lines.filter((line) => line.kind !== "del").map((line) => line.text)).toEqual(next);
    const rows = diffRows(lines, new Set());
    expect(rows.filter((row) => row.hidden > 0)).toEqual([
      { at: 0, hidden: 27 },
      { at: 34, hidden: 663 },
      { at: 705, hidden: 7293 },
      { at: 8005, hidden: 997 },
    ]);
    expect(rows).toHaveLength(4 + 3 * 6 + 4);
    expect(diffRows(lines, new Set([0]))[0]).toEqual({ at: 0, hidden: 0 });
  });

  it("keeps a large rewrite correct", () => {
    const old = Array.from({ length: 6000 }, (_, n) => `old ${n % 50}`);
    const next = Array.from({ length: 6000 }, (_, n) => `new ${n % 50}`);
    const lines = diffLines({ type: "diff", path: "f", oldText: old.join("\n"), newText: next.join("\n"), unified: null });
    expect(lines).toHaveLength(12000);
  });

  it("marks a file that ends without a newline", () => {
    const kinds = (oldText: string, newText: string) =>
      diffLines({ type: "diff", path: "f", oldText, newText, unified: null }).map((line) => line.kind);
    expect(kinds("a\nb", "a\nb\n")).toEqual(["ctx", "del", "end", "add"]);
    expect(kinds("a\nb\n", "a\nb\n")).toEqual([]);
    const unified = "@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n";
    expect(diffLines({ type: "diff", path: "f", oldText: null, newText: null, unified }).map((line) => line.kind)).toEqual(["hunk", "del", "end", "add"]);
  });
});
