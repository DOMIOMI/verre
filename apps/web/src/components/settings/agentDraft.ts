import { useEffect, useState } from "react";
import type { AgentSettings } from "~/api/types";

export function envText(env: Record<string, string>) {
  return Object.entries(env)
    .map(([key, value]) => `${key}=${value}`)
    .join("\n");
}

export function parseEnv(text: string) {
  const env: Record<string, string> = {};
  for (const line of text.split("\n")) {
    const index = line.indexOf("=");
    if (index > 0) env[line.slice(0, index).trim()] = line.slice(index + 1);
  }
  return env;
}

/** Numbers of the lines `parseEnv` would drop: not blank, and without a name before `=`. */
export function badEnvLines(text: string): number[] {
  return text.split("\n").flatMap((line, index) => (line.trim() && !line.slice(0, Math.max(0, line.indexOf("="))).trim() ? [index + 1] : []));
}

/** FNV-1a, to tell apart names an ASCII slug cannot. */
function nameHash(name: string) {
  let hash = 0x811c9dc5;
  for (const byte of new TextEncoder().encode(name)) hash = Math.imul(hash ^ byte, 0x01000193) >>> 0;
  return hash.toString(36);
}

/** The stable id of a custom agent, from its name. A name with letters an ASCII slug would drop,
 * such as a Chinese one, adds a hash of the whole name. */
export function customAgentId(name: string) {
  const trimmed = name.trim();
  const slug = trimmed
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  const lossless = !/[^\p{ASCII}]/u.test(trimmed.replace(/[^\p{L}\p{N}]/gu, ""));
  if (!trimmed || (slug && lossless)) return slug;
  return `${slug || "agent"}-${nameHash(trimmed)}`;
}

/** Follows the saved text, and keeps an edit until that text itself changes. */
function useSavedText(saved: string) {
  const state = useState(saved);
  const [, setText] = state;
  useEffect(() => setText(saved), [saved, setText]);
  return state;
}

/** The launch options being edited. Every save and reconnect replaces the whole settings object,
 * so edits are kept by comparing content, not identity. */
export function useAgentDraft(settings: AgentSettings) {
  const [binary, setBinary] = useSavedText(settings.binaryPath ?? "");
  const [args, setArgs] = useSavedText(settings.extraArgs.join("\n"));
  const [env, setEnv] = useSavedText(envText(settings.env));
  return { binary, setBinary, args, setArgs, env, setEnv };
}
