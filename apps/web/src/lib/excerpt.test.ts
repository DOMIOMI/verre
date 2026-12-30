import { expect, it } from "vitest";
import { PREVIEW, replyPreview } from "./excerpt";

it("starts at the first prose of an answer", () => {
  const answer =
    "## Answer 24\n\nThe **cache key** in `module_24` is [stale](a.md), not *new*.\n\n```rust\nfn case_24() {}\n```\n\n| a | b |\n|--|--|\n| 1 | 2 |\n\n1. Then `a_b` and snake_case * 2";
  expect(replyPreview(answer)).toBe("The cache key in module_24 is stale, not new. Then a_b and snake_case * 2");
  expect(replyPreview("# Only a title\n")).toBe("Only a title");
  expect(replyPreview("```\nlet x = 1;\n```")).toBe("let x = 1;");
  expect(replyPreview("| a | b |\n|--|--|\n| 1 | 2 |")).toBe("a · b 1 · 2");
  expect([...replyPreview("word ".repeat(99))]).toHaveLength(PREVIEW + 1);
});
