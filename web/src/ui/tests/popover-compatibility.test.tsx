import * as Popover from "@kobalte/core/popover";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";
import { quietSolid } from "./quietSolid";

afterEach(cleanup);

it("opens a popover, activates content, dismisses, reopens and disposes", () =>
  quietSolid(async () => {
    const confirm = vi.fn();
    const view = render(() => (
      <>
        <button type="button">Outside</button>
        <Popover.Root>
          <Popover.Trigger>Details</Popover.Trigger>
          <Popover.Portal>
            <Popover.Content>
              <Popover.CloseButton onClick={confirm}>
                Confirm
              </Popover.CloseButton>
            </Popover.Content>
          </Popover.Portal>
        </Popover.Root>
      </>
    ));
    const trigger = view.getByText("Details");
    const open = async () => {
      fireEvent.click(trigger);
      return screen.findByRole("dialog");
    };
    const closed = () =>
      waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await open();
    const button = screen.getByText("Confirm");
    button.focus();
    fireEvent.click(button);
    expect(confirm).toHaveBeenCalledOnce();
    await closed();
    fireEvent.keyDown(await open(), { key: "Escape" });
    await closed();
    await open();
    await new Promise((resolve) => setTimeout(resolve, 5));
    fireEvent.pointerDown(view.getByText("Outside"), {
      button: 0,
      pointerType: "mouse",
    });
    await closed();
    await open();
    view.unmount();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
  }));
