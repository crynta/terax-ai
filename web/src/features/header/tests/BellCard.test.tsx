import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";
import BellCard from "@/features/header/BellCard";
vi.mock("@/core/commands", () => ({ commands: {} }));
vi.mock("@/core/state", () => ({ useTopic: () => ({}) }));
vi.mock("@/features/agents/ForYou", () => ({
  ForYou: () => <div data-testid="for-you">For you</div>,
}));
vi.mock("@/features/settings/agents/BellStates", () => ({
  BellStates: () => <div role="status">Open sessions need a restart</div>,
}));
afterEach(cleanup);
it("puts For you before what an agent still needs", async () => {
  render(() => (
    <BellCard onLand={async () => {}} onOpenTab={() => {}} onClose={() => {}} />
  ));
  const status = await screen.findByRole("status");
  expect(
    screen.getByTestId("for-you").compareDocumentPosition(status) &
      Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();
});
