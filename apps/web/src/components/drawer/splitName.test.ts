import { describe, expect, it } from "vitest";
import { splitName } from "./splitName";

describe("splitName", () => {
  it("keeps the extension and a little of the name before it", () => {
    expect(splitName("OfflineFlashLicenseArchitecture.md")).toEqual({ stem: "OfflineFlashLicenseArchitec", tail: "ture.md" });
    expect(splitName("离线授权架构设计说明文档草稿.md")).toEqual({ stem: "离线授权架构设计说明", tail: "文档草稿.md" });
  });

  it("leaves short names whole", () => {
    expect(splitName("main.rs")).toEqual({ stem: "", tail: "main.rs" });
    expect(splitName(".gitignore")).toEqual({ stem: ".gitig", tail: "nore" });
  });

  it("never keeps a tail as long as the name", () => {
    expect(splitName("v1.averyveryverylongsuffixwithoutmeaning")).toEqual({ stem: "v1.averyveryverylongsuffixwithoutmea", tail: "ning" });
  });
});
