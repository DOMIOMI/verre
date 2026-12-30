import { digitOf } from "~/lib/digit";

export function questionShortcutIndex(
  event: Pick<KeyboardEvent, "key" | "code" | "composedPath">,
  card: EventTarget,
): number | null {
  // React events can bubble through a portal even when focus is outside the card's DOM.
  if (!event.composedPath().includes(card)) return null;
  const digit = digitOf(event);
  return digit ? digit - 1 : null;
}
