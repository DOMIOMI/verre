import { create } from "zustand";
import { RpcFailure } from "~/api/protocol";
import type { ErrorCode } from "~/api/types";
import { type MessageKey, translate } from "~/i18n";
import { resolvedLanguage, usePrefs } from "./prefs";

export interface ToastAction {
  label: string;
  onClick: () => void;
}

export interface Toast {
  id: number;
  kind: "error" | "info" | "success";
  text: string;
  action?: ToastAction;
}

export const useToasts = create<{ toasts: Toast[] }>(() => ({ toasts: [] }));

let nextId = 1;

function push(kind: Toast["kind"], text: string, action?: ToastAction): number | undefined {
  if (kind === "error" && !action && useToasts.getState().toasts.some((toast) => toast.kind === kind && toast.text === text)) return;
  const id = nextId++;
  useToasts.setState((state) => ({ toasts: [...state.toasts.slice(-3), { id, kind, text, action }] }));
  setTimeout(() => dismiss(id), action ? 5500 : kind === "error" ? 6000 : 3000);
  return id;
}

export function dismiss(id: number) {
  useToasts.setState((state) => ({ toasts: state.toasts.filter((toast) => toast.id !== id) }));
}

export const toast = {
  error: (text: string, action?: ToastAction) => push("error", text, action),
  info: (text: string, action?: ToastAction) => push("info", text, action),
  success: (text: string, action?: ToastAction) => push("success", text, action),
};

/** Failures the core names, so they read in the user's language. */
const WORDED: Partial<Record<ErrorCode, MessageKey>> = {
  permissions_widened: "error.permissionsWidened",
  folder_missing: "error.folderMissing",
  not_a_folder: "error.notAFolder",
  file_missing: "error.fileMissing",
  access_denied: "error.accessDenied",
  save_failed: "error.saveFailed",
  disk_full: "error.diskFull",
  no_opener: "error.noOpener",
  no_editor: "error.noEditor",
  no_terminal: "error.noTerminal",
};

export function errorMessage(error: unknown) {
  if (error instanceof RpcFailure && error.code === "background_work") return backgroundMessage(error.message);
  const worded = error instanceof RpcFailure ? WORDED[error.code as ErrorCode] : undefined;
  if (worded) return translate(resolvedLanguage(usePrefs.getState().language), worded);
  const message = error instanceof Error ? error.message : String(error);
  if (error instanceof RpcFailure && error.code === "busy" && message === "Thread input queue is full")
    return translate(resolvedLanguage(usePrefs.getState().language), "error.queueFull");
  // What an agent says about signing in is its own; without that, the card on screen says more.
  if (error instanceof RpcFailure && error.code === "auth_required" && !message.startsWith("JSON-RPC"))
    return translate(resolvedLanguage(usePrefs.getState().language), "composer.needsSignIn");
  // The agent's own words, without the protocol's framing.
  return message.replace(/JSON-RPC error -?\d+: /g, "");
}

/** The core counts the processes; the wording is the client's. */
function backgroundMessage(message: string) {
  const lang = resolvedLanguage(usePrefs.getState().language);
  const count = /^(\d+) background process/.exec(message)?.[1];
  const active = /^(\d+) active conversation/.exec(message)?.[1];
  if (active) return translate(lang, "error.activeConversations", { count: active });
  if (!count) return translate(lang, "error.backgroundRestart");
  return translate(lang, "error.backgroundWork", { count });
}
