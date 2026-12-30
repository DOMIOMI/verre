import { renderToStaticMarkup } from "react-dom/server";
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

const { Markdown } = await import("./Markdown");

const render = (text: string) => renderToStaticMarkup(<Markdown text={text} />);

it("draws one checkbox per task item, on the same line as its text", () => {
  const tight = render("- [ ] write\n- [x] test");
  expect(tight).not.toContain("[ ]");
  expect(tight).not.toContain("[x]");
  expect(tight.match(/type="checkbox"/g)).toHaveLength(2);
  expect(tight).toContain('<li class="task-list-item"><input type="checkbox" readOnly=""/>write</li>');

  const loose = render("- [ ] write\n\n- [x] test");
  expect(loose).not.toContain("[ ]");
  expect(loose.match(/type="checkbox"/g)).toHaveLength(2);
  expect(loose).toContain('<p><input type="checkbox" readOnly=""/>write</p>');
});

it("renders remote and inline data markdown images instead of plain text", () => {
  const remote = render("![Diagram](https://example.com/diagram.png)");
  expect(remote).toContain('<img src="https://example.com/diagram.png" alt="Diagram"');

  const dataUri = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a1X8AAAAASUVORK5CYII=";
  const inlineImg = render(`![Pixel](${dataUri})`);
  expect(inlineImg).toContain(`<img src="${dataUri}" alt="Pixel"`);
});
