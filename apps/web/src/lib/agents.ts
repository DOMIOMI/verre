import type { AgentInfo } from "~/api/types";

/** Whether turning agents off left nothing to start a thread with, rather than none being installed. */
export function allTurnedOff(agents: readonly AgentInfo[], isEnabled: (id: string) => boolean): boolean {
  if (agents.some((agent) => agent.installed && isEnabled(agent.id))) return false;
  return agents.some((agent) => agent.installed) || (agents.length > 0 && !agents.some((agent) => isEnabled(agent.id)));
}
