import { describe, expect, it } from "vitest";
import source from "../../../../crates/verre-proto/src/files.rs?raw";
import { OUTSIDE, RUN, openChoices, openLabel, openOnClick, within } from "./openWith";

describe("opening files", () => {
  it("knows the kinds the core knows", () => {
    const kinds = (name: string) => new Set([...new RegExp(`const ${name}:[^=]*= &\\[([^\\]]*)\\]`).exec(source)![1]!.matchAll(/"([^"]+)"/g)].map((match) => match[1]));
    expect(RUN).toEqual(kinds("RUN"));
    expect(OUTSIDE).toEqual(kinds("OUTSIDE"));
  });

  it("offers what suits a file", () => {
    const all = ["preview", "default", "editor", "reveal", "copy"];
    for (const [path, local, offered, clicked, edited] of [
      ["a.rs", true, all, "preview", "editor"],
      ["a.html", true, all, "preview", "editor"],
      ["a.png", true, all, "preview", "editor"],
      ["a.pdf", true, ["preview", "default", "reveal", "copy"], "default", "default"],
      ["A.DOCX", true, ["default", "reveal", "copy"], "default", "default"],
      ["a.zip", true, ["default", "reveal", "copy"], "reveal", "reveal"],
      ["a.sh", true, ["preview", "editor", "reveal", "copy"], "preview", "editor"],
      ["a.exe", true, ["reveal", "copy"], "reveal", "reveal"],
      ["src/", true, ["editor", "reveal", "copy"], "reveal", "editor"],
      ["a.rs", false, ["preview", "copy"], "preview", "preview"],
      ["a.pdf", false, ["preview", "copy"], "preview", "preview"],
      ["a.zip", false, ["copy"], "copy", "copy"],
    ] as const) {
      expect(openChoices(path, local), path).toEqual(offered);
      expect(openOnClick(path, local), path).toBe(clicked);
      expect(openOnClick(path, local, true), path).toBe(edited);
    }
    expect(openOnClick("\\\\server\\share\\a.pdf", true)).toBe("copy");
    expect(openLabel("default", "x/index.html")).toBe("open.browser");
    expect(openLabel("default", "a.pdf")).toBe("open.default");
  });

  it("finds a path inside a folder", () => {
    expect(within("/a/b/c.png", "/a/b/")).toBe("c.png");
    expect(within("/a/bc.png", "/a/b")).toBeNull();
    expect(within("/a", "")).toBeNull();
  });
});
