import { beforeEach, expect, it, vi } from "vitest";

const request = vi.fn();
const api = { request };
vi.mock("~/api/client", () => ({ client: () => api, connection: () => api, isMock: false }));

vi.hoisted(() => {
  const storage = { getItem: () => null, setItem: () => undefined, removeItem: () => undefined };
  const listen = () => undefined;
  Object.assign(globalThis, {
    window: globalThis,
    addEventListener: listen,
    matchMedia: () => ({ matches: false, addEventListener: listen }),
    requestAnimationFrame: listen,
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

const { actions, useStore } = await import("./store");
const { RpcFailure } = await import("~/api/protocol");

const option = (currentValue: string) => ({ id: "preset", currentValue });
const changes = () => request.mock.calls.filter(([method]) => method === "threads.setOption").map(([, params]) => params);

beforeEach(() => {
  request.mockReset();
  request.mockImplementation(async (method: string, params: { allowBackgroundRelease?: boolean }) => {
    if (method !== "threads.setOption") return new Promise(() => undefined);
    if (!params.allowBackgroundRelease) throw new RpcFailure("background_work", "busy");
    return { options: [option("all")] };
  });
  useStore.setState({ open: { thread: { options: [option("default")] } }, detachPrompt: null } as never);
});

it("asks before reloading over background work and applies the option once allowed", async () => {
  const applied = actions.setOption("thread", "preset", "all");
  await vi.waitFor(() => expect(useStore.getState().detachPrompt?.kind).toBe("reload"));
  expect(changes()).toHaveLength(1);
  actions.dismissDetachPrompt(true);
  await expect(applied).resolves.toBe(true);
  expect(changes()[1]).toEqual({ threadId: "thread", optionId: "preset", value: "all", allowBackgroundRelease: true });
});

it("leaves the option alone when the reload is declined", async () => {
  const applied = actions.setOption("thread", "preset", "all");
  await vi.waitFor(() => expect(useStore.getState().detachPrompt?.kind).toBe("reload"));
  actions.dismissDetachPrompt();
  await expect(applied).resolves.toBe(false);
  expect(changes()).toHaveLength(1);
  expect(useStore.getState().detachPrompt).toBeNull();
});
