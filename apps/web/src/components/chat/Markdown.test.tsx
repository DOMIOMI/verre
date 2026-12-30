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

const { Markdown, picturePath } = await import("./Markdown");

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

it("titles GitHub alerts and keeps other quotes as they are", () => {
  const alert = render("> [!WARNING]\n> Not in **production**.");
  expect(alert).toContain('data-alert="warning"');
  expect(alert).toContain("Warning</div><p>Not in <strong>production</strong>.</p></div>");
  expect(render("> [!WARNING] now\n> text")).toContain("<blockquote>");
});

it("numbers footnotes by first mention and leaves a mention without a note as written", () => {
  const html = render("One[^b] and two[^a], none[^c].\n\n[^a]: First **a**\n[^b]: https://example.com\n    more\n\nAfter");
  expect(html).toContain('One<sup data-anchor="fnref:1">');
  expect(html).toContain("none[^c].");
  expect(html).not.toContain("[^a]:");
  expect(html.indexOf("After")).toBeLessThan(html.indexOf('data-anchor="fn:1"'));
  expect(html).toMatch(/data-anchor="fn:2"><p>First <strong>a<\/strong><\/p>/);
});

it("draws only bare tags that style their words", () => {
  expect(render("H<sub>2</sub>O and <kbd>Ctrl</kbd>")).toContain("H<sub>2</sub>O and <kbd>Ctrl</kbd>");
  expect(render("| a |\n|--|\n| x<br>y |")).toContain("x<br/>y");
  for (const text of ['<sub onclick="x">2</sub>', "<b>x</b>", "a <sub>2"]) expect(render(text)).toContain(text.split(">")[0]!.replace("<", "&lt;").replaceAll('"', "&quot;"));
});

it("links a table of contents to the headings that exist", () => {
  const html = render("[a](#installation) [b](#%E6%95%85%E9%9A%9C%E6%8E%92%E6%9F%A5) [c](#usage-1) [d](#gone)\n\n# Installation\n## \u6545\u969c\u6392\u67e5\n## Usage\n## Usage");
  expect(html).toContain('<a href="#installation">a</a>');
  expect(html).toContain('data-anchor="\u6545\u969c\u6392\u67e5"');
  expect(html).toContain('data-anchor="usage-1"');
  expect(html.match(/<a /g)).toHaveLength(3);
});

it("never reads a document's picture from another server", () => {
  for (const [document, href] of [
    ["a/b.md", "//evil/share/a.png"],
    ["a/b.md", "%2F%5Cevil/share/a.png"],
    ["b.md", "x/..///evil/share/a.png"],
    ["C:/w/b.md", "../..///evil/share/a.png"],
    ["//nas/docs/b.md", "//evil/docs/a.png"],
    ["a/b.md", "https://evil/a.png"],
  ] as const) {
    expect(picturePath(document, href), href).toBeNull();
  }
  expect(picturePath("a/b.md", "my%20pic.png")).toBe("a/my pic.png");
  expect(picturePath("\\\\NAS\\docs\\b.md", "a.png")).toBe("//NAS/docs/a.png");
});
