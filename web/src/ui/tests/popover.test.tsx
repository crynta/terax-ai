import { HoverAnchor, HoverPopover } from "@/ui/HoverPopover";
import { Popover } from "@/ui/Popover";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { expect, it } from "vitest";
import { quietSolid } from "./quietSolid";

it("keeps a hover card open across its trigger and content without moving focus", () =>
  quietSolid(async () => {
    const view = render(() => (
      <HoverPopover
        label="Model context usage"
        trigger={(anchor) => (
          <HoverAnchor
            as="button"
            onFocus={anchor.show}
            onBlur={anchor.leave}
            onPointerEnter={anchor.enter}
            onPointerLeave={anchor.leave}
            onClick={anchor.show}
          >
            Usage
          </HoverAnchor>
        )}
      >
        Estimated tokens
      </HoverPopover>
    ));
    const trigger = screen.getByRole("button", { name: "Usage" });
    fireEvent.pointerEnter(trigger, { pointerType: "mouse" });
    const panel = await screen.findByRole("dialog");
    expect(document.activeElement).toBe(document.body);
    fireEvent.pointerLeave(trigger, {
      relatedTarget: panel,
      pointerType: "mouse",
    });
    fireEvent.pointerEnter(panel, {
      relatedTarget: trigger,
      pointerType: "mouse",
    });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.getByText("Estimated tokens")).toBeTruthy();
    fireEvent.pointerLeave(panel, { pointerType: "mouse" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    trigger.focus();
    await screen.findByRole("dialog");
    fireEvent.keyDown(trigger, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(trigger);
    fireEvent.click(trigger);
    await screen.findByRole("dialog");
    view.unmount();
  }));

it("focuses the requested popover field and restores focus only for an internal dismissal", () =>
  quietSolid(async () => {
    const view = render(() => (
      <>
        <button type="button">Outside</button>
        <Popover
          label="Choose model"
          initialFocus="input"
          trigger={(trigger) => (
            <button type="button" onClick={trigger.toggle}>
              Models
            </button>
          )}
        >
          {(close) => (
            <>
              <input aria-label="Search" />
              <button type="button" onClick={close}>
                Choose
              </button>
            </>
          )}
        </Popover>
      </>
    ));
    const trigger = screen.getByText("Models");
    fireEvent.click(trigger);
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole("textbox")),
    );
    fireEvent.click(screen.getByText("Choose"));
    await waitFor(() => expect(document.activeElement).toBe(trigger));
    fireEvent.click(trigger);
    await screen.findByRole("textbox");
    await new Promise((resolve) => setTimeout(resolve, 0));
    const outside = screen.getByText("Outside");
    outside.focus();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(outside);
    fireEvent.click(trigger);
    await screen.findByRole("textbox");
    view.unmount();
  }));
