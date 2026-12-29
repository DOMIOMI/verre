import { afterAll, expect, it, vi } from "vitest";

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

/** Just enough of the DOM for the walk: text nodes, elements and ranges. */
class FakeText {
  readonly nodeType = 3;
  constructor(readonly nodeValue: string) {}
}

class FakeElement {
  readonly nodeType = 1;
  readonly tagName: string;
  constructor(
    tag: string,
    readonly childNodes: (FakeElement | FakeText)[],
    private readonly skip = false,
  ) {
    this.tagName = tag.toUpperCase();
  }
  matches(selector: string) {
    return this.skip && selector.includes("[data-find-skip]");
  }
}

vi.stubGlobal("Node", { TEXT_NODE: 3 });
vi.stubGlobal("Element", FakeElement);
Object.assign(document, {
  createRange: () => {
    const range = { start: "", end: "" };
    return Object.assign(range, {
      setStart: (node: FakeText, offset: number) => (range.start = node.nodeValue.slice(offset)),
      setEnd: (node: FakeText, offset: number) => (range.end = node.nodeValue.slice(0, offset)),
    });
  },
});

afterAll(() => vi.unstubAllGlobals());

const { collectFindRanges } = await import("./threadFind");

function message(...children: (FakeElement | FakeText)[]) {
  return Object.assign(new FakeElement("div", children), { closest: () => ({ dataset: { itemId: "a" } }) });
}

it("does not match across a formula it skips", () => {
  const scope = message(
    new FakeElement("p", [new FakeText("其中"), new FakeElement("span", [new FakeText("$x$")], true), new FakeText("是变量")]),
    new FakeElement("p", [new FakeText("这里写着中是")]),
  );
  const found = collectFindRanges({ querySelectorAll: () => [scope] } as unknown as ParentNode, "中是");
  expect(found.map((match) => [match.occurrence, match.range])).toMatchObject([[0, { start: "中是", end: "这里写着中是" }]]);
});
