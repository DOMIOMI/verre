/** The digit of a key press. The number row types punctuation on layouts such as French, so there
 * its position decides. */
export function digitOf(event: Pick<KeyboardEvent, "key" | "code">): number | null {
  if (/^[0-9]$/.test(event.key)) return Number(event.key);
  const row = /^Digit([0-9])$/.exec(event.code);
  return row ? Number(row[1]) : null;
}
