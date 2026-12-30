/** Characters that change how text looks without showing themselves: direction controls,
 * zero-width characters, fillers and control characters other than tab and line breaks. */
const HIDDEN =
  /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f\u00ad\u061c\u115f\u1160\u180e\u200b-\u200f\u202a-\u202e\u2060-\u206f\u3164\ufeff\uffa0\ufff9-\ufffb]|[\u{e0000}-\u{e007f}]|\r(?!\n)/gu;

const JOINERS = new Set(["\u200c", "\u200d"]);

/** Text the user is about to approve, with every hidden character spelled out as `⟨U+202E⟩`. A
 * joiner after a non-ASCII character is ordinary writing (emoji, Persian, Hindi) and stays. */
export function revealHidden(text: string): string {
  return text.replace(HIDDEN, (char, offset: number) => {
    if (JOINERS.has(char) && offset > 0 && text.charCodeAt(offset - 1) > 0x7f) return char;
    return `⟨U+${char.codePointAt(0)!.toString(16).toUpperCase().padStart(4, "0")}⟩`;
  });
}
