import { describe, expect, it } from "vitest";
import type { AgentInfo } from "~/api/types";
import { allTurnedOff } from "./agents";

const agent = (id: string, installed: boolean) => ({ id, installed }) as AgentInfo;

describe("allTurnedOff", () => {
  const agents = [agent("installed", true), agent("preset", false)];

  it("notices that no installed agent is on, even with a missing preset left on", () => {
    expect(allTurnedOff(agents, (id) => id === "preset")).toBe(true);
    expect(allTurnedOff(agents, () => false)).toBe(true);
    expect(allTurnedOff(agents, (id) => id === "installed")).toBe(false);
  });

  it("leaves a machine without agents to the not-found message", () => {
    expect(allTurnedOff([agent("preset", false)], () => true)).toBe(false);
    expect(allTurnedOff([agent("preset", false)], () => false)).toBe(true);
    expect(allTurnedOff([], () => false)).toBe(false);
  });
});
