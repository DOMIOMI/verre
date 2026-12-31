// Turn folds adapted from T3 Code's deriveTurnFolds in MessagesTimeline.logic.ts (MIT).
import type { Item, ItemOf } from "~/api/types";
import { answerMarkdown } from "./math";
import { subagentItems } from "./subagent";

/** How the thread's last turn stands when its history holds no turn end. */
export type TurnTail = "running" | "error" | "settled";

export interface FoldSummary {
  durationMs: number | null;
  steps: number;
  notes: number;
  failed: number;
}

export type Segment =
  | { kind: "item"; item: Item; muted: boolean }
  /** Consecutive steps outside a fold; `limit` keeps only the latest in view. */
  | { kind: "steps"; id: string; items: Item[]; limit: number | null }
  /** `items` are the folded ones; an open fold lists them again after it, in their places. */
  | { kind: "fold"; id: string; items: Item[]; open: boolean; summary: FoldSummary };

export const LIVE_STEP_LIMIT = 5;
/** Intermediate replies wider than this stay on screen. CJK and fullwidth characters take two columns. */
export const NARRATION_COLUMNS = 200;

const WIDE =
  /[\u1100-\u115f\u2e80-\u303e\u3041-\u33ff\u3400-\u4dbf\u4e00-\u9fff\ua000-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe4f\uff00-\uff60\uffe0-\uffe6\u{1f300}-\u{1f64f}\u{1f900}-\u{1f9ff}\u{20000}-\u{3fffd}]/u;
/** A heading, quote, code fence, list item or table row at the start of a line. */
const BLOCK_MARKDOWN = /^ {0,3}(?:#{1,6}\s|>|```|~~~|[-*+]\s|\d{1,9}[.)]\s|\||:?-{3,}:?\s*\|)/m;

export function displayColumns(text: string) {
  let columns = 0;
  for (const character of text) columns += WIDE.test(character) ? 2 : 1;
  return columns;
}

/** Short process talk such as "Let me check the tests." rather than content worth rereading. */
export function isNarration(text: string) {
  const body = text.trim();
  return !BLOCK_MARKDOWN.test(body) && !/\n[ \t\r]*\n/.test(body) && displayColumns(body) <= NARRATION_COLUMNS;
}

export function isPendingRequest(item: Item): item is ItemOf<"request"> {
  return item.type === "request" && item.resolution === null && !item.autoAllowed;
}

export function isUnsettled(item: Item) {
  return (
    ((item.type === "agent_message" || item.type === "reasoning") && item.streaming) ||
    (item.type === "tool_call" && (item.status === "in_progress" || item.status === "pending")) ||
    isPendingRequest(item)
  );
}

function isStartupConfigNotice(text: string) {
  return (
    text.includes("unrecognized configuration setting") ||
    text.includes("Under-development features enabled:") ||
    text.includes("suppress_unstable_features_warning")
  );
}

/** Work shown as a compact row. Child threads, warnings and errors keep their own place. */
export function isStep(item: Item) {
  switch (item.type) {
    case "reasoning":
      return true;
    case "tool_call":
      return item.childThreadIds.length === 0 && !subagentItems(item);
    case "notice":
      return item.level === "info" || (item.level === "warning" && isStartupConfigNotice(item.text));
    case "request":
      return !isPendingRequest(item);
    default:
      return false;
  }
}

/** Turns as the timeline holds them: a prompt opens one, its turn end closes it, a steer joins it. */
export function splitTurns(items: Item[]): Item[][] {
  const turns: Item[][] = [];
  const seenTurnIds = new Set<string>();
  let current: Item[] = [];
  for (const item of items) {
    if (item.type === "user_message") {
      const opensTurn = !item.turnId || !seenTurnIds.has(item.turnId);
      if (item.turnId) seenTurnIds.add(item.turnId);
      if (opensTurn && current.length > 0) {
        turns.push(current);
        current = [];
      }
      current.push(item);
    } else {
      current.push(item);
      if (item.type === "turn_end") {
        turns.push(current);
        current = [];
      }
    }
  }
  if (current.length > 0) turns.push(current);
  return turns;
}

function turnEnd(turn: Item[]) {
  const last = turn.at(-1);
  return last?.type === "turn_end" ? last : null;
}

/** Turns still being worked on. A steer whose turn is not yet known keeps the one before it open. */
function openTurns(turns: Item[][], tail: TurnTail) {
  const open = turns.map(() => false);
  if (tail !== "running") return open;
  for (let index = turns.length - 1; index >= 0; index -= 1) {
    const next = turns[index + 1];
    const first = next?.[0];
    const continues = !next || (open[index + 1]! && first?.type === "user_message" && !first.turnId);
    open[index] = continues && !turnEnd(turns[index]!);
  }
  return open;
}

/** Only a turn that ended normally folds; one the history closed without an end counts as normal. */
function canFold(turn: Item[], open: boolean, failedTail: boolean) {
  const end = turnEnd(turn);
  if (end) return end.stopReason === "end_turn";
  return !open && !failedTail && !turn.some(isUnsettled);
}

function isAnswerPhase(item: ItemOf<"agent_message">) {
  return item.phase === "final_answer" || item.phase === "partial_answer";
}

function lastReply(turn: Item[]) {
  return turn.findLastIndex((item) => item.type === "agent_message" && (item.streaming || item.text.trim() !== ""));
}

/** What a finished turn tucks away, one group for each stretch between steers: its steps and narration, never its last reply. */
function foldedGroups(turn: Item[]) {
  const reply = lastReply(turn);
  const lastWork = turn.findLastIndex((item) => item.type === "reasoning" || item.type === "tool_call");
  const folds = (item: Item, index: number) => {
    if (item.type !== "agent_message") return isStep(item);
    if (item.streaming || index >= reply || isAnswerPhase(item)) return false;
    return item.phase === "commentary" || (index < lastWork && isNarration(item.text));
  };
  const groups: Item[][] = [[]];
  turn.forEach((item, index) => {
    if (item.type === "user_message") groups.push([]);
    else if (folds(item, index)) groups.at(-1)!.push(item);
  });
  // A lone step is no shorter folded.
  return groups.filter((group) => group.length > 1 || group[0]?.type === "agent_message");
}

/** Narration that later tool calls have moved past. What answers something keeps the colour of an
 * answer wherever it stands, and a turn that ended normally keeps its last reply as one. */
function mutedReplies(turn: Item[], answered: boolean) {
  const muted = new Set<string>();
  const reply = lastReply(turn);
  let followedByTool = false;
  for (let index = turn.length - 1; index >= 0; index -= 1) {
    const item = turn[index]!;
    if (item.type === "tool_call") followedByTool = true;
    else if (item.type === "agent_message" && followedByTool && !isAnswerPhase(item) && !(answered && index === reply)) {
      if (item.phase === "commentary" || isNarration(item.text)) muted.add(item.id);
    }
  }
  return muted;
}

/**
 * Timeline rows for the loaded items. `expanded` holds the ids of folds the reader opened and
 * `hidden` returns every folded item, open fold or not.
 */
export function buildSegments(items: Item[], tail: TurnTail, expanded: ReadonlySet<string>) {
  const turns = splitTurns(items);
  const open = openTurns(turns, tail);
  const segments: Segment[] = [];
  const hidden = new Set<string>();
  turns.forEach((turn, turnIndex) => {
    const live = open[turnIndex]!;
    const failedTail = tail === "error" && turnIndex === turns.length - 1;
    const normal = canFold(turn, live, failedTail);
    const groups = normal ? foldedGroups(turn) : [];
    const groupOf = new Map(groups.flatMap((group) => group.map((item) => [item.id, group] as const)));
    const muted = mutedReplies(turn, normal);
    const end = turnEnd(turn);
    for (const item of turn) {
      const folded = groupOf.get(item.id);
      if (folded) {
        hidden.add(item.id);
        // Named after its last item, which stays when older history loads above.
        const id = `fold:${folded.at(-1)!.id}`;
        const isOpen = expanded.has(id);
        if (item === folded[0]) {
          segments.push({
            kind: "fold",
            id,
            items: folded,
            open: isOpen,
            summary: {
              // The top line keeps the whole turn's time, steers included.
              durationMs: folded === groups[0] ? (end?.durationMs ?? null) : null,
              steps: folded.filter((entry) => entry.type !== "agent_message").length,
              notes: folded.filter((entry) => entry.type === "agent_message").length,
              failed: folded.filter((entry) => entry.type === "tool_call" && entry.status === "failed").length,
            },
          });
        }
        if (!isOpen) continue;
      }
      const previous = segments.at(-1);
      if (!isStep(item)) segments.push({ kind: "item", item, muted: !!folded || muted.has(item.id) });
      else if (previous?.kind === "steps") previous.items.push(item);
      else segments.push({ kind: "steps", id: item.id, items: [item], limit: live ? LIVE_STEP_LIMIT : null });
    }
  });
  return { segments, hidden };
}

/**
 * The replies each turn leaves on screen, for copying. A `turn_end` owns its turn's answer; a turn
 * that the native history closed without one gets a copy-only footer on its last settled reply.
 */
export function answersByTurn(items: Item[], running: boolean, hidden: ReadonlySet<string>) {
  const ends = new Map<string, string>();
  const fallbacks = new Map<string, string>();
  const turns = splitTurns(items);
  const open = openTurns(turns, running ? "running" : "settled");
  turns.forEach((turn, index) => {
    const texts: string[] = [];
    let lastAnswer: string | null = null;
    let unsettled = false;
    for (const item of turn) {
      if (item.type === "user_message" || item.type === "turn_end") continue;
      if (isUnsettled(item)) unsettled = true;
      if (item.type === "agent_message" && !item.streaming && !hidden.has(item.id) && item.text.trim()) {
        texts.push(answerMarkdown(item.text));
        lastAnswer = item.id;
      }
    }
    const end = turnEnd(turn);
    if (end) ends.set(end.id, texts.join("\n\n"));
    else if (lastAnswer && !unsettled && !open[index]) fallbacks.set(lastAnswer, texts.join("\n\n"));
  });
  return { ends, fallbacks };
}
