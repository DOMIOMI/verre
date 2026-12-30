import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, expect, it, vi } from "vitest";
import { RpcFailure } from "~/api/protocol";

const request = vi.fn();
const api = { request };
vi.mock("~/api/client", () => ({ client: () => api, connection: () => api, isMock: false }));
vi.mock("./DrawerHeader", () => ({ DrawerCloseButton: () => null, DrawerHeader: () => null }));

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

const { actions, useStore } = await import("~/state/store");
const { ChangesPanel } = await import("./ChangesPanel");

const panel = () => {
  // A static render reads the store's initial state.
  Object.assign(useStore.getInitialState(), useStore.getState());
  return renderToStaticMarkup(<ChangesPanel threadId="thread" />);
};
const status = (files: string[]) => ({
  isRepo: true, root: "/repo", branch: "main", dirty: files.length > 0,
  files: files.map((path) => ({ path, status: "modified", additions: 1, deletions: 0 })),
});

beforeEach(() => {
  useStore.setState({ threads: { thread: { id: "thread", cwd: "/repo" } }, gitStatus: {}, gitStatusErrors: {} } as never);
});

it("says why the Git status could not be read instead of showing no changes", async () => {
  request.mockRejectedValueOnce(new RpcFailure("internal", "Git command timed out"));
  await actions.refreshGitStatus("/repo");
  expect(panel()).toContain("Could not read Git status.");
  expect(panel()).toContain("Git command timed out");
  expect(panel()).not.toContain("No edited files");
});

it("keeps the last known changes beside the error until a read succeeds", async () => {
  request.mockResolvedValueOnce(status(["src/a.ts"]));
  await actions.refreshGitStatus("/repo");
  request.mockRejectedValueOnce(new RpcFailure("internal", "Could not read Git status"));
  await actions.refreshGitStatus("/repo");
  expect(panel()).toContain("a.ts");
  expect(panel()).toContain("Could not read Git status");

  request.mockResolvedValueOnce(status([]));
  await actions.refreshGitStatus("/repo");
  expect(panel()).toContain("Working tree is clean.");
  expect(panel()).not.toContain("Could not read Git status");
});

it("reads again after a read that a newer change may have overtaken", async () => {
  request.mockReset();
  let first!: (value: unknown) => void;
  request.mockReturnValueOnce(new Promise((resolve) => (first = resolve)));
  request.mockResolvedValueOnce(status(["late.ts"]));
  const reads = [actions.refreshGitStatus("/repo"), actions.refreshGitStatus("/repo"), actions.refreshGitStatus("/repo")];
  first(status([]));
  await Promise.all(reads);
  expect(request).toHaveBeenCalledTimes(2);
  expect(panel()).toContain("late.ts");
  expect(useStore.getState().gitReading).toEqual({});
});

it("says how many files there really are, conflicts first in red", async () => {
  request.mockResolvedValueOnce({
    ...status([]), dirty: true, total: 601,
    files: [
      { path: "merge.txt", status: "conflicted", additions: 1, deletions: 1 },
      { path: "node_modules/", status: "untracked", additions: null, deletions: null, files: 400 },
    ],
  });
  await actions.refreshGitStatus("/repo");
  const html = panel();
  expect(html).toContain("401 of 601 files shown");
  expect(html).toContain("400 files");
  expect(html).toContain('title="Has conflicts">!');
});
