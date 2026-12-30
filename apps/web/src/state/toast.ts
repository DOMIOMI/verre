import { create } from "zustand";
import { RpcFailure } from "~/api/protocol";
import { translate } from "~/i18n";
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

export function errorMessage(error: unknown) {
  if (error instanceof RpcFailure && error.code === "background_work") return backgroundMessage(error.message);
  if (error instanceof RpcFailure && error.code === "permissions_widened")
    return translate(resolvedLanguage(usePrefs.getState().language), "error.permissionsWidened");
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
  if (active) return translate(lang, active === "1" ? "error.activeConversationsOne" : "error.activeConversations", { count: active });
  if (!count) return translate(lang, "error.backgroundRestart");
  return translate(lang, count === "1" ? "error.backgroundWorkOne" : "error.backgroundWork", { count });
}
