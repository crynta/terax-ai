import type { ItemRef } from "@/features/github/lib/links";
import { createSignal } from "solid-js";

/** A worker comments can be sent to. A session in a terminal needs none. */
export type ReviewAgent = {
  key: string;
  name: string;
};

export type ReviewTarget = {
  /** Any folder inside the checkout. */
  folder: string;
  agent?: ReviewAgent;
  /** Stay on the newest change. */
  follow: boolean;
  /** Take the keyboard. Off when an agent opens it beside a terminal in use. */
  focus: boolean;
  /** A pull request or issue takes the place of the changes. */
  item?: ItemRef;
};

const [target, setTarget] = createSignal<ReviewTarget>();
export const reviewTarget = target;

/**
 * Opens the review card for a checkout, beside the terminal. Give the agent
 * whose work it is, so comments can go back to it, and `follow` while it works.
 */
export function openReview(
  next: Pick<ReviewTarget, "folder" | "agent"> & Partial<ReviewTarget>,
) {
  setTarget({ follow: false, focus: true, ...next });
}

export const closeReview = () => setTarget(undefined);
