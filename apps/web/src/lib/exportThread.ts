import { client } from "~/api/client";
import type { Item, ThreadSummary, ToolContent } from "~/api/types";
import { answerMarkdown } from "~/components/chat/math";
import { isNarration, splitTurns } from "~/components/chat/turnFold";
import { saveBlob } from "./download";
import { linkMarkdown, threadLabel } from "./format";
import { copyText } from "./utils";
import { useStore } from "~/state/store";

/** Fetches all older pages of a thread so export/copy never silently truncates long threads.
 * A thread that is not open is read from its newest item without subscribing to it. */
export async function loadAllThreadItems(threadId: string): Promise<Item[]> {
  const open = useStore.getState().open[threadId];
  const items = open ? [...open.items] : [];
  const seen = new Set(items.map((item) => item.id));
  let before = open ? items[0]?.ordinal : Number.MAX_SAFE_INTEGER;
  let hasMore = open ? open.hasMore : true;
  while (hasMore) {
    if (before == null) throw new Error("Incomplete thread history");
    const page = await client().request("threads.items", { threadId, before, limit: 500, collapsed: true });
    const oldest = page.items[0]?.ordinal;
    if (oldest == null && !open && !page.hasMore) break;
    if (oldest == null || oldest >= before) throw new Error("Thread history changed during export");
    for (const item of page.items) {
      if (seen.has(item.id)) continue;
      seen.add(item.id);
      items.push(item);
    }
    before = oldest;
    hasMore = page.hasMore;
  }
  return items.sort((a, b) => a.ordinal - b.ordinal);
}

/** Process talk before the last step of a turn, once a later reply answers it. */
function skippedNarration(items: Item[]): Set<string> {
  const skipped = new Set<string>();
  for (const turn of splitTurns(items)) {
    const lastReply = turn.findLastIndex((item) => item.type === "agent_message" && item.text.trim() !== "");
    const lastWork = turn.findLastIndex((item) => item.type === "reasoning" || item.type === "tool_call");
    for (const item of turn.slice(0, Math.max(0, Math.min(lastReply, lastWork)))) {
      if (item.type === "agent_message" && isNarration(item.text)) skipped.add(item.id);
    }
  }
  return skipped;
}

function contentMarkdown(block: ToolContent): string {
  switch (block.type) {
    case "text":
      return `~~~\n${block.text}\n~~~`;
    case "link":
      return linkMarkdown(block);
    case "image":
    case "unsupported":
      return `[${block.type === "image" ? "image" : block.kind}]`;
    default:
      return "";
  }
}

export function formatThreadMarkdown(summary: ThreadSummary, items: Item[], agentName: string): string {
  const skipped = skippedNarration(items);
  const lines: string[] = [`# ${threadLabel(summary)}`, ""];
  const meta = [agentName, summary.cwd].filter(Boolean).join(" · ");
  if (meta) {
    lines.push(`> ${meta}`, "");
  }

  const sections: { role: "user" | "assistant"; parts: string[] }[] = [];
  const push = (role: "user" | "assistant", text: string) => {
    const trimmed = text.trim();
    if (!trimmed) return;
    const last = sections.at(-1);
    if (last && last.role === role) last.parts.push(trimmed);
    else sections.push({ role, parts: [trimmed] });
  };

  for (const item of items) {
    if (item.type === "user_message") {
      const parts: string[] = [];
      for (const block of item.content) {
        if (block.type === "text" && block.text.trim()) parts.push(block.text.trim());
        else if (block.type === "image") parts.push("[image]");
        else if (block.type === "file") parts.push(`@${block.path}`);
      }
      push("user", parts.join("\n\n"));
    } else if (item.type === "agent_message" && !skipped.has(item.id) && item.text.trim()) {
      push("assistant", answerMarkdown(item.text));
    } else if (item.type === "agent_content") {
      for (const block of item.content) push("assistant", contentMarkdown(block));
    }
  }

  for (const section of sections) {
    lines.push(section.role === "user" ? "## User" : `## ${agentName}`, "", section.parts.join("\n\n"), "");
  }
  return `${lines.join("\n").trimEnd()}\n`;
}

export function safeMarkdownFilename(title: string) {
  const clean = title
    .trim()
    .replace(/[<>:"/\\|?*\x00-\x1f]+/g, "-")
    .replace(/\s+/g, " ")
    .replace(/^[.\s-]+|[.\s-]+$/g, "")
    .slice(0, 80);
  const prefix = /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\.|$)/i.test(clean) ? "_" : "";
  return `${prefix}${clean || "conversation"}.md`;
}

/** Resolves to "empty" when the thread has no messages to copy. */
export async function copyThreadAsMarkdown(summary: ThreadSummary, agentName: string): Promise<boolean | "empty"> {
  const items = await loadAllThreadItems(summary.id);
  const conversation = items.some((item) => item.type === "user_message" || (item.type === "agent_message" && item.text.trim()));
  if (!conversation) return "empty";
  return copyText(formatThreadMarkdown(summary, items, agentName));
}

export async function exportThreadAsMarkdown(summary: ThreadSummary, agentName: string): Promise<void> {
  const items = await loadAllThreadItems(summary.id);
  const md = formatThreadMarkdown(summary, items, agentName);
  await saveBlob(safeMarkdownFilename(threadLabel(summary)), new Blob([md], { type: "text/markdown;charset=utf-8" }));
}
