import {
  connectAgentEvents,
  subscribeAgentEvents,
} from "@/modules/control/agents";
import { applyDecisionEvent, type PhoneDecision } from "./lib/decisions";

let pending: readonly PhoneDecision[] = [];

/** Permission requests agents are holding open for an answer from a phone. */
export function currentDecisions(): readonly PhoneDecision[] {
  return pending;
}

/**
 * While phone access runs, agents that support it hold their permission
 * requests for an answer from Terax (their own prompt stays on screen meanwhile),
 * and the phone can answer them. Disconnecting hands every held request back.
 */
export function connectPhoneDecisions(): () => void {
  const stopEvents = subscribeAgentEvents((event) => {
    pending = applyDecisionEvent(pending, event);
  });
  const stopDecisions = connectAgentEvents(() => undefined, {
    decisions: true,
  });
  return () => {
    stopEvents();
    stopDecisions();
    pending = [];
  };
}
