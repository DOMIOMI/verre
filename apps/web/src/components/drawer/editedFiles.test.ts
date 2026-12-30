import { expect, it, vi } from "vitest";
import type { Item, ToolContent } from "~/api/types";

vi.mock("~/api/client", () => ({ client: () => ({}), connection: () => ({}), isMock: false }));

vi.hoisted(() => {
  const storage = { getItem: () => null, setItem: () => undefined, removeItem: () => undefined };
  const listen = () => undefined;
  Object.assign(globalThis, {
    window: globalThis,
    addEventListener: listen,
    matchMedia: () => ({ matches: false, addEventListener: listen }),
    localStorage: storage,
    sessionStorage: storage,
    location: { search: "", pathname: "/", hash: "", protocol: "http:", hostname: "localhost" },
    history: { state: null, replaceState: listen },
    document: {
      addEventListener: listen,
      querySelector: () => null,
      documentElement: { dataset: {}, classList: { toggle: listen }, style: { setProperty: listen, removeProperty: listen } },
    },
  });
});

const { editedFiles } = await import("./ChangesPanel");

const edit = (id: string, content: ToolContent[]) => ({ id, type: "tool_call", kind: "edit", status: "completed", input: null, output: null, content }) as unknown as Item;
const diff = (path: string) => ({ type: "diff", path, oldText: "a", newText: "b", unified: null }) as ToolContent;

it("shows the diff it has while a newer one is read, and counts the edit once", () => {
  const omitted: ToolContent = { type: "omitted", files: [{ path: "a.ts", additions: 5, deletions: 2 }, { path: "b.ts", additions: 1, deletions: 0 }], exitCode: null, subagent: false };
  const [a, b] = editedFiles([edit("1", [omitted, diff("a.ts")])]);
  expect(a).toMatchObject({ path: "a.ts", additions: 5, deletions: 2, blocks: [diff("a.ts")], omitted: ["1"] });
  expect(b).toMatchObject({ path: "b.ts", additions: 1, blocks: [], omitted: ["1"] });
  expect(editedFiles([edit("1", [diff("a.ts")])])[0]).toMatchObject({ additions: 1, deletions: 1, omitted: [] });
});
