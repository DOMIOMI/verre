import { describe, expect, it } from "vitest";
import { htmlAsMarkdown } from "./htmlMarkdown";

const lines = (text: string) => text.split("\n").map((line) => line.trimEnd()).filter(Boolean);

// The cases of `common_html_reads_as_markdown` in crates/verre-client/src/markdown.rs.
describe("HTML among Markdown", () => {
  it("reads the common tags", () => {
    expect(htmlAsMarkdown(`see <img src="a b.png" alt='x [y]' width=3>`)).toBe("see ![x \\[y\\]](<a b.png>)");
    expect(htmlAsMarkdown('<a href="https://x.test/?a&amp;b">go</a>')).toBe("[go](<https://x.test/?a&b>)");
    expect(htmlAsMarkdown('<a href="https://x.test"><img alt="logo" src="l.png"></a>')).toBe("[logo](<https://x.test>)");
    expect(lines(htmlAsMarkdown("<details>\n<summary><b>More</b> here</summary>\n\ntext\n\n</details>"))).toEqual(["**More here**", "text"]);
  });

  it("leaves words and code as they are", () => {
    for (const text of [
      "use <summary> for it",
      "`<details>`",
      "a <a> b",
      "<img>",
      "<!-- note -->",
      "<div>x</div>",
      'write `<img src="a.png">`',
      '```html\n<img src="a.png">\n```',
      '~~~\n<a href="x">y</a>',
      '> ```\n> <img src="a.png">\n> ```',
      'code:\n\n    <img src="a.png">\n\ntext',
      '1. ```html\n   <img src="a.png">\n\n   <a href="x">y</a>\n   ```',
    ]) {
      expect(htmlAsMarkdown(text), text).toBe(text);
    }
    expect(htmlAsMarkdown('```\nx\n```\n<img src="a.png">')).toBe("```\nx\n```\n![](<a.png>)");
    expect(htmlAsMarkdown('- a\n\n    <img src="a.png">')).toBe("- a\n\n    ![](<a.png>)");
  });

  it("leaves out the layout of a document", () => {
    const page = '<!-- note -->\n<h1 align="center">T</h1>\n<p align="center">\n<img src="a.png">\n</p>';
    expect(lines(htmlAsMarkdown(page, true))).toEqual(["# T", "![](<a.png>)"]);
    expect(lines(htmlAsMarkdown('<h1><img src="l.png"> Name</h1>', true))).toEqual(["# ![](<l.png>) Name"]);
  });
});
