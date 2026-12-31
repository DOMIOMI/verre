import { beforeEach, expect, it, vi } from "vitest";
import type { PrefsData } from "./prefs";

const { heard, stored, view } = vi.hoisted(() => {
  const heard: Record<string, (event: { key: string | null }) => void> = {};
  const stored = new Map<string, string>();
  const view = { hidden: false, focused: true };
  const listen = () => undefined;
  const storage = {
    getItem: (key: string) => stored.get(key) ?? null,
    setItem: (key: string, value: string) => void stored.set(key, value),
    removeItem: (key: string) => void stored.delete(key),
  };
  Object.assign(globalThis, {
    window: globalThis,
    addEventListener: (type: string, listener: (event: { key: string | null }) => void) => {
      heard[type] = listener;
    },
    matchMedia: () => ({ matches: false, addEventListener: listen }),
    requestAnimationFrame: listen,
    localStorage: storage,
    sessionStorage: storage,
    location: { search: "", pathname: "/", hash: "", protocol: "http:", hostname: "localhost" },
    history: { state: null, replaceState: listen },
    document: {
      addEventListener: listen,
      querySelector: () => null,
      hasFocus: () => view.focused,
      get hidden() {
        return view.hidden;
      },
      documentElement: { dataset: {}, classList: { toggle: listen, contains: () => false, add: listen, remove: listen }, style: { setProperty: listen, removeProperty: listen } },
    },
  });
  return { heard, stored, view };
});

vi.mock("~/api/client", () => {
  const api = { request: () => new Promise(() => undefined) };
  return { client: () => api, connection: () => api, isMock: false };
});

const { actions, useStore } = await import("./store");
const { getPrefs, savePrefs, usePrefs } = await import("./prefs");

const KEY = "verre:prefs";
const kept = () => JSON.parse(stored.get(KEY) ?? "{}") as PrefsData;

/** Another window saves: it writes everything it knows, changed or not. */
function otherWindow(patch: PrefsData) {
  stored.set(KEY, JSON.stringify({ ...kept(), ...patch }));
  heard.storage!({ key: KEY });
}

beforeEach(() => {
  view.focused = true;
  savePrefs({ unreadCompleted: {}, theme: "light", sidebarWidth: 300 });
  useStore.setState({ unreadCompleted: {}, route: { view: "empty" } as never });
});

it("shows and clears the unread marks another window set and cleared", () => {
  otherWindow({ unreadCompleted: { a: true, b: true } });
  expect(useStore.getState().unreadCompleted).toEqual({ a: true, b: true });
  otherWindow({ unreadCompleted: { b: true } });
  expect(useStore.getState().unreadCompleted).toEqual({ b: true });
});

it("does not undo what another window changed when it saves something else", () => {
  otherWindow({ unreadCompleted: { a: true }, theme: "dark" });
  savePrefs({ sendKey: "mod+enter" as never });
  expect(kept()).toMatchObject({ unreadCompleted: { a: true }, theme: "dark" });
  expect(usePrefs.getState().theme).toBe("dark");
});

it("folds projects and filters as another window did, and keeps that when folding more", () => {
  otherWindow({ projectExpanded: { "/a": false }, filters: { showInternal: true } as never });
  expect(useStore.getState().filters.showInternal).toBe(true);
  actions.toggleProject("/b", false);
  expect(kept().projectExpanded).toEqual({ "/a": false, "/b": false });
  expect(useStore.getState().projectExpanded).toEqual({ "/a": false, "/b": false });
});

it("keeps its own layout", () => {
  usePrefs.setState({ sidebarWidth: 300 });
  otherWindow({ sidebarWidth: 220 });
  expect(usePrefs.getState().sidebarWidth).toBe(300);
});

it("counts a reply on screen here as read, but only while the user is in this window", () => {
  useStore.setState({ route: { view: "thread", threadId: "a" } as never });
  otherWindow({ unreadCompleted: { a: true, b: true } });
  expect(kept().unreadCompleted).toEqual({ b: true });
  view.focused = false;
  otherWindow({ unreadCompleted: { a: true, b: true } });
  expect(useStore.getState().unreadCompleted).toEqual({ a: true, b: true });
});

it("forgets nothing when the browser's storage is emptied", () => {
  otherWindow({ unreadCompleted: { a: true } });
  stored.clear();
  heard.storage!({ key: KEY });
  expect(getPrefs().unreadCompleted).toEqual({ a: true });
});
