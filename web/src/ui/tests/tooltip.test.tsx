import * as Tooltip from "@kobalte/core/tooltip";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { afterEach, expect, it } from "vitest";
import { quietSolid } from "./quietSolid";

afterEach(cleanup);

it("shows a tooltip on focus and hover, dismisses and disposes while open", () =>
  quietSolid(async () => {
    const view = render(() => (
      <>
        <button type="button">Outside</button>
        <Tooltip.Root openDelay={0} closeDelay={0}>
          <Tooltip.Trigger>Help</Tooltip.Trigger>
          <Tooltip.Portal>
            <Tooltip.Content>Hint</Tooltip.Content>
          </Tooltip.Portal>
        </Tooltip.Root>
      </>
    ));
    const trigger = view.getByText("Help");
    trigger.focus();
    await screen.findByRole("tooltip");
    fireEvent.keyDown(trigger, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
    fireEvent.pointerEnter(trigger, { pointerType: "mouse" });
    await screen.findByRole("tooltip");
    await new Promise((resolve) => setTimeout(resolve, 5));
    fireEvent.pointerDown(view.getByText("Outside"), {
      button: 0,
      pointerType: "mouse",
    });
    await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
    fireEvent.pointerEnter(trigger, { pointerType: "mouse" });
    await screen.findByRole("tooltip");
    view.unmount();
    expect(document.querySelector('[role="tooltip"]')).toBeNull();
  }));
