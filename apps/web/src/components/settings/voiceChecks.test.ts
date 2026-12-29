import { expect, it } from "vitest";
import { isEndpointUrl, oneSidedTermLines } from "./voiceChecks";

it("accepts only addresses the core can save", () => {
  expect(isEndpointUrl("")).toBe(true);
  expect(isEndpointUrl("http://127.0.0.1:8080/v1/audio/transcriptions")).toBe(true);
  for (const bad of ["localhost:8080", "127.0.0.1", "ftp://host/x", "http://user:key@host/"]) {
    expect(isEndpointUrl(bad)).toBe(false);
  }
});

it("finds replacement lines with an empty side", () => {
  expect(oneSidedTermLines("Tailscale\nclaude = Claude\nheard =\n= written\na\\=b = c")).toEqual([3, 4]);
});
