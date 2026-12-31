import type { Item } from "~/api/types";

export type TurnMeta = {
  startedAt: number | null;
  changed: boolean;
  /** The agent answered a message with nothing at all. */
  silent: boolean;
};

/** When each turn began, and whether it ran with another model or effort than the one before. */
export function turnMeta(items: Item[]) {
  const meta = new Map<string, TurnMeta>();
  let startedAt: number | null = null;
  let model: string | null = null;
  let effort: string | null = null;
  let asked = false;
  let responded = false;
  for (const item of items) {
    if (item.type === "user_message") {
      startedAt ??= item.ts;
      asked = true;
    } else if (item.type !== "turn_end") responded = true;
    if (item.type !== "turn_end") continue;
    const run = item.run;
    const differs = (now: string | null | undefined, before: string | null) => !!now && !!before && now !== before;
    meta.set(item.id, {
      startedAt: startedAt ?? (item.ts != null && item.durationMs != null ? item.ts - item.durationMs : null),
      changed: differs(run?.model, model) || differs(run?.effort, effort),
      silent: asked && !responded,
    });
    model = run?.model ?? model;
    effort = run?.effort ?? effort;
    startedAt = null;
    asked = false;
    responded = false;
  }
  return meta;
}
