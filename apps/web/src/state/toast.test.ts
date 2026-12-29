import { expect, it, vi } from "vitest";
import { RpcFailure } from "~/api/protocol";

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

const { errorMessage } = await import("./toast");

it("words background work itself and keeps the count", () => {
  const busy = (message: string) => errorMessage(new RpcFailure("background_work", message));
  expect(busy("52 background process(es) in this agent runtime are still running")).toContain("52 background processes");
  expect(busy("1 background process(es) in this agent runtime are still running")).toMatch(/^A background process/);
  expect(busy("Wait for the agent's background processes before restarting the session")).toContain("shared runtime");
});

it("drops the protocol framing from an agent's error", () => {
  expect(errorMessage(new RpcFailure("internal", "JSON-RPC error -32603: sample timed out"))).toBe("sample timed out");
  expect(errorMessage(new Error("JSON-RPC error -32602: Invalid params"))).toBe("Invalid params");
});
