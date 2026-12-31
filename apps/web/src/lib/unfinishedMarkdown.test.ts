import { describe, expect, it } from "vitest";
import cases from "./unfinishedMarkdown.cases.json";
import { completeMarkdown } from "./unfinishedMarkdown";

describe("completeMarkdown", () => {
  it.each(cases as [string, string][])("%j", (written, shown) => {
    expect(completeMarkdown(written)).toBe(shown);
  });

  it("completes any prefix of a document", () => {
    const text = "# T *a*\n\n- [ ] **b `c` [d *e*](https://f.g/_h_)** ~~i~~\n\n| a | **b** |\n|---|---|\n| _c_ | ![d](e) |\n\n```rust\nlet a = b[0] * *c;\n```\n\n> 1. 好**的**`x``y`` z`\\*";
    for (let at = 0; at < text.length; at += 1) completeMarkdown(text.slice(0, at));
    expect(completeMarkdown(text)).toBe(text);
  });
});
