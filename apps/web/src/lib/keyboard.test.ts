import { expect, it, vi } from "vitest";

vi.hoisted(() => {
  const storage = { getItem: () => null, setItem: () => undefined, removeItem: () => undefined };
  const listen = () => undefined;
  Object.assign(globalThis, {
    window: globalThis,
    addEventListener: listen,
    matchMedia: () => ({ matches: false, addEventListener: listen }),
    localStorage: storage,
    sessionStorage: storage,
    location: { search: "?lang=en", pathname: "/", hash: "", protocol: "http:", hostname: "localhost" },
    history: { state: null, replaceState: listen },
    document: {
      addEventListener: listen,
      querySelector: () => null,
      documentElement: { dataset: {}, classList: { toggle: listen }, style: { setProperty: listen, removeProperty: listen } },
    },
  });
});

const { binding, bindingProblem, COMMANDS, defaultBinding } = await import("./keyboard");

it("lets a function key stand alone", () => {
  for (const key of ["f1", "f9", "f12", "f19"]) expect(bindingProblem("palette", key)).toBeNull();
  expect(bindingProblem("palette", "a")).toEqual({ kind: "modifier" });
});

it("keeps the text editing keys for the text fields", () => {
  for (const key of ["mod+c", "mod+v", "mod+x", "mod+a", "mod+z", "mod+y", "mod+shift+z", "mod+shift+v"]) {
    expect(bindingProblem("stop", key)).toEqual({ kind: "taken", by: "keys.editing" });
  }
  // A saved choice from before the keys were reserved no longer applies.
  expect(binding("stop", { stop: "mod+c" })).toBe(defaultBinding("stop"));
  expect(binding("stop", { stop: "" })).toBe("");
});

it("keeps every default binding allowed", () => {
  for (const { id } of COMMANDS) expect(bindingProblem(id, defaultBinding(id)), id).toBeNull();
});
