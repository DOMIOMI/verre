/** Whether the core takes `value` as a voice endpoint. Empty clears the setting. */
export function isEndpointUrl(value: string): boolean {
  const text = value.trim();
  if (!text) return true;
  try {
    const url = new URL(text);
    return (url.protocol === "http:" || url.protocol === "https:") && !url.username && !url.password;
  } catch {
    return false;
  }
}

/** Numbers of the “heard = written” lines with nothing on one side, split where the core splits:
 * at the first `=` that is not escaped. */
export function oneSidedTermLines(text: string): number[] {
  return text.split("\n").flatMap((raw, index) => {
    const line = raw.trim();
    const unescaped = [...line.matchAll(/=/g)].find((match) => line[match.index - 1] !== "\\");
    const at = unescaped?.index ?? line.indexOf("=");
    return at < 0 || (line.slice(0, at).trim() && line.slice(at + 1).trim()) ? [] : [index + 1];
  });
}
