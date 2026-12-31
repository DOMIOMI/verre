import { describe, expect, it } from "vitest";
import { basename, contextLevel, formatBytes, formatCountdown, normalizePathKey, relativeTime, relativeToCwd, requestHeading, samePath, shortVersion, tildePath, formatWait } from "./format";

describe("contextLevel", () => {
  const usage = { input: 9, cachedInput: null, output: null, reasoning: null, contextUsed: null, contextWindow: null };
  it("reads token counts, then a reported percentage, and never guesses", () => {
    expect(contextLevel({ ...usage, contextUsed: 25, contextWindow: 200 })).toEqual({ percent: 13, tokens: { used: 25, window: 200 } });
    expect(contextLevel({ ...usage, contextUsed: 300, contextWindow: 200 })?.percent).toBe(100);
    expect(contextLevel({ ...usage, contextUsed: 0, contextWindow: 200 })?.percent).toBe(0);
    expect(contextLevel({ ...usage, contextPercent: 0 })).toEqual({ percent: 0 });
    expect(contextLevel({ ...usage, contextPercent: 42 })).toEqual({ percent: 42 });
    expect(contextLevel({ ...usage, contextWindow: 200 })).toBeNull();
    expect(contextLevel(null)).toBeNull();
  });
});

describe("relativeTime", () => {
  const now = new Date(2026, 11, 29).getTime();
  const at = (days: number, locale: string) => relativeTime(now - days * 86_400_000, (key) => key, now, locale);
  it("names the year once it is another one", () => {
    expect(at(200, "en")).toBe("Jun 12");
    expect(at(370, "en")).toBe("Dec 2025");
    expect(at(370, "zh")).toBe("2025年12月");
  });
});

describe("normalizePathKey", () => {
  it.each([
    ["C:\\Users\\Chris\\project\\", "c:/users/chris/project"],
    ["c:/users/chris/project", "c:/users/chris/project"],
    ["\\\\?\\C:\\Repo", "c:/repo"],
    ["\\\\?\\UNC\\server\\share\\dir", "//server/share/dir"],
    ["C:\\", "c:/"],
    ["C:", "c:/"],
    ["/home/chris/Project/", "/home/chris/Project"],
    ["/", "/"],
    ["  ", ""],
    [null, ""],
  ])("%s → %s", (input, expected) => {
    expect(normalizePathKey(input)).toBe(expected);
  });

  it("treats Windows paths case-insensitively and POSIX paths case-sensitively", () => {
    expect(samePath("D:\\Dev\\Verre", "d:/dev/verre/")).toBe(true);
    expect(samePath("/srv/Verre", "/srv/verre")).toBe(false);
    expect(samePath("", "")).toBe(false);
  });
});

describe("tildePath", () => {
  it("shortens the home folder and its children", () => {
    expect(tildePath("C:\\Users\\Chris\\code", "C:\\Users\\Chris")).toBe("~\\code");
    expect(tildePath("/home/chris", "/home/chris")).toBe("~");
  });

  it("leaves a sibling that only shares a prefix with the home folder", () => {
    expect(tildePath("C:\\Users\\Christopher\\code", "C:\\Users\\Chris")).toBe("C:\\Users\\Christopher\\code");
    expect(tildePath("/home/chrisx/a", "/home/chris")).toBe("/home/chrisx/a");
  });
});

describe("small formatters", () => {
  it("words a wait as whole minutes or seconds", () => {
    const t = ((key: string, vars: Record<string, unknown>) => `${key} ${Object.values(vars).join(" ")}`) as never;
    expect([30, 60, 120, 90].map((seconds) => formatWait(seconds, t))).toEqual([
      "duration.seconds 30",
      "time.minutes 1",
      "time.minutes 2",
      "duration.minutes 1 30",
    ]);
  });

  it("formats countdowns", () => {
    expect(formatCountdown(120_000)).toBe("2:00");
    expect(formatCountdown(119_001)).toBe("2:00");
    expect(formatCountdown(65_000)).toBe("1:05");
    expect(formatCountdown(9_100)).toBe("0:10");
    expect(formatCountdown(0)).toBe("0:00");
    expect(formatCountdown(-500)).toBe("0:00");
  });

  it("formats sizes", () => {
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(20 * 1024)).toBe("20 KB");
    expect(formatBytes(263 * 1024 * 1024)).toBe("263 MB");
    expect(formatBytes(3.5 * 1024 ** 3)).toBe("3.5 GB");
  });

  it("finds the last path segment on either platform", () => {
    expect(basename("D:\\Dev\\Projects\\verre\\")).toBe("verre");
    expect(basename("/home/chris/notes.md")).toBe("notes.md");
    expect(basename(null)).toBe("");
  });

  it("shows paths inside the folder relative to it", () => {
    expect(relativeToCwd("D:\\Repo\\src\\main.rs", "D:\\Repo")).toBe("src/main.rs");
    expect(relativeToCwd("D:\\Repository\\a.rs", "D:\\Repo")).toBe("D:/Repository/a.rs");
  });

  it("extracts the version number an agent reports", () => {
    expect(shortVersion("devin 3000.16.11 (75828d707425)")).toBe("3000.16.11");
    expect(shortVersion("2.1.346 (Claude Code)")).toBe("2.1.346");
    expect(shortVersion("0.174.0-alpha.17")).toBe("0.174.0-alpha.17");
  });
});

describe("requestHeading", () => {
  it("does not repeat the detail under it", () => {
    expect(requestHeading("npm test", " npm test\n")).toBeNull();
    expect(requestHeading("`npm test`", "npm test")).toBeNull();
    expect(requestHeading("Run command: npm test", "npm test")).toBe("Run command");
    expect(requestHeading("Run `npm test`", "npm test")).toBe("Run");
    expect(requestHeading("运行命令：npm test", "npm test")).toBe("运行命令");
    expect(requestHeading("Run tests", "npm test")).toBe("Run tests");
    expect(requestHeading("Update docs", "s")).toBe("Update docs");
    expect(requestHeading("npm test in ~/app", "npm test")).toBe("npm test in ~/app");
    expect(requestHeading("Bash", null)).toBe("Bash");
  });
});
