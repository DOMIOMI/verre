import { beforeEach, expect, it, vi } from "vitest";
import type { Item, ServerEvent, ToolContent } from "~/api/types";

const request = vi.fn();
let deliver: (event: ServerEvent) => void = () => undefined;
const api = {
  request,
  start: () => undefined,
  status: () => "open",
  onStatus: () => () => undefined,
  onEvent: (listener: typeof deliver) => {
    deliver = listener;
    return () => undefined;
  },
};
vi.mock("~/api/client", () => ({ client: () => api, connection: () => api, isMock: false }));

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

const { actions, startSync, useStore } = await import("./store");

const call = (id: string, content: ToolContent[]) =>
  ({ id, type: "tool_call", kind: "edit", status: "completed", input: null, output: null, content, childThreadIds: [] }) as unknown as Item;
const collapsed = (id: string) => call(id, [{ type: "omitted", files: [], exitCode: null, subagent: false }]);
const ids = Array.from({ length: 100 }, (_, index) => `call-${index}`);
const stillCollapsed = () => useStore.getState().open.thread!.items.filter((item) => item.type === "tool_call" && item.content[0]?.type === "omitted").map((item) => item.id);

beforeEach(() => {
  useStore.setState({ open: { thread: { items: ids.map(collapsed) } } } as never);
});

it("reads a file's many edits without using up the connection's requests", async () => {
  const waiting: (() => void)[] = [];
  let most = 0;
  request.mockImplementation(
    (_method: string, { itemId }: { itemId: string }) =>
      new Promise((resolve) => {
        waiting.push(() => resolve({ item: call(itemId, [{ type: "text", text: "body" }]) }));
        most = Math.max(most, waiting.length);
      }),
  );

  let left = ids;
  while (left.length > 0) {
    void actions.loadToolBodies("thread", left);
    waiting.shift()!();
    await new Promise((resolve) => setTimeout(resolve));
    expect(stillCollapsed().length).toBe(left.length - 1);
    left = stillCollapsed();
  }

  expect(request.mock.calls.map(([, params]) => params.itemId)).toEqual(ids);
  expect(most).toBeLessThanOrEqual(8);
});

it("reads a call again when it changed meanwhile, and keeps the older body until then", async () => {
  const answers: ((text: string) => void)[] = [];
  request.mockResolvedValue({});
  startSync();
  request.mockImplementation(
    (_method: string, { itemId }: { itemId: string }) =>
      new Promise((resolve) => answers.push((text) => resolve({ item: call(itemId, [{ type: "text", text }]) }))),
  );
  useStore.setState({ open: { thread: { seq: 1, items: [collapsed("a")] } } } as never);
  const shown = () => (useStore.getState().open.thread!.items[0] as Extract<Item, { type: "tool_call" }>).content.map((block) => (block.type === "text" ? block.text : block.type));

  const first = actions.loadToolBody("thread", "a");
  deliver({ event: "thread.event", data: { threadId: "thread", seq: 2, event: { type: "item_updated", item: collapsed("a") } } } as never);
  answers.shift()!("one");
  expect(await first).toBe(true);
  expect(shown()).toEqual(["omitted", "one"]);

  const second = actions.loadToolBody("thread", "a");
  answers.shift()!("two");
  expect(await second).toBe(false);
  expect(shown()).toEqual(["two"]);

  deliver({ event: "thread.event", data: { threadId: "thread", seq: 3, event: { type: "item_updated", item: collapsed("a") } } } as never);
  expect(shown()).toEqual(["omitted", "two"]);
});
