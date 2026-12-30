import type { Item, ItemOf, ToolContent } from "~/api/types";

type Call = ItemOf<"tool_call">;

/** The summary of a call whose body still has to be read, or read again. */
export function omittedBody(item: Item) {
  if (item.type !== "tool_call") return null;
  const block = item.content[0];
  return block?.type === "omitted" ? block : null;
}

/** What the counts and names of a call come from: the summary that stands in for its body, not also
 * the older body kept behind it. */
export function summed(content: ToolContent[]) {
  return content[0]?.type === "omitted" ? content.slice(0, 1) : content;
}

/** The body to show for a call. While a newer one is on its way this is the last one read, kept
 * behind the summary. */
export function bodyOf(call: Call) {
  return omittedBody(call) ? call.content.slice(1) : call.content;
}

function hasBody(call: Call) {
  return bodyOf(call).length > 0 || call.input !== null || call.output !== null;
}

/** Keeps the body last read behind the summary of a call that has changed since. */
export function keepBody(item: Item, last: Item | undefined): Item {
  const summary = omittedBody(item);
  if (!summary || item.type !== "tool_call" || last?.type !== "tool_call" || !hasBody(last)) return item;
  return { ...item, content: [summary, ...bodyOf(last)], input: last.input, output: last.output };
}

function isShown(item: Item) {
  switch (item.type) {
    case "agent_message":
    case "reasoning":
      return item.text.trim() !== "";
    case "agent_content":
    case "tool_call":
    case "notice":
      return true;
    default:
      return false;
  }
}

/**
 * The steps of a subagent that ran inside this call, for agents that nest them in the call's output
 * instead of giving the subagent a session of its own. Null when the call is not such a subagent;
 * empty when it has nothing to show yet or its steps were left out of the history page.
 */
export function subagentItems(call: Call): Item[] | null {
  const output = call.output;
  const nested = output === null || typeof output !== "object" || Array.isArray(output) ? null : output["subagentItems"];
  if (!Array.isArray(nested) || nested.length === 0) return omittedBody(call)?.subagent ? [] : null;
  // A step is live only while the call is: stopping the call leaves its open steps unfinished.
  const ordinal = call.status === "in_progress" ? call.ordinal : -1;
  return (nested as unknown as (Partial<Pick<Item, "id" | "ts" | "turnId">> & { kind?: object | null } | null)[])
    .filter((step) => typeof step?.id === "string" && typeof step.kind === "object" && step.kind !== null)
    .map((step) => ({ ...step!.kind, id: step!.id, ts: step!.ts ?? null, turnId: step!.turnId ?? null, ordinal }) as Item)
    .filter(isShown);
}

/** One line on what the subagent did last. */
export function subagentActivity(call: Call, items: Item[]): string {
  const omitted = omittedBody(call);
  if (omitted) return omitted.activity ?? "";
  for (let index = items.length - 1; index >= 0; index -= 1) {
    const item = items[index]!;
    if (item.type === "tool_call") return item.title;
    if (item.type === "agent_message" || item.type === "reasoning") {
      return item.text.trim().split("\n", 1)[0]!;
    }
  }
  return "";
}
