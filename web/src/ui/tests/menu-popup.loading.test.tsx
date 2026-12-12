import { MenuItem } from "@/ui/menu-items";
import { DropdownMenu } from "@/ui/menu-popup";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { expect, it, vi } from "vitest";

const gate = vi.hoisted(() => {
  let open = () => {};
  const promise = new Promise<void>((resolve) => {
    open = resolve;
  });
  return { promise, open: () => open() };
});
vi.mock("@/ui/menu-surface", async (importOriginal) => {
  await gate.promise;
  return importOriginal();
});

it("consumes the outside click while the first dropdown is loading", async () => {
  const outside = vi.fn();
  const view = render(() => (
    <>
      <DropdownMenu
        trigger={(trigger) => (
          <button
            type="button"
            onClick={trigger.toggle}
            aria-expanded={trigger.open() ? "true" : "false"}
          >
            Open
          </button>
        )}
      >
        {() => <MenuItem>First item</MenuItem>}
      </DropdownMenu>
      <button type="button" onClick={outside}>
        Outside
      </button>
    </>
  ));
  try {
    const trigger = screen.getByRole("button", { name: "Open" });
    fireEvent.click(trigger);
    flush();
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    expect(screen.queryByRole("menu")).toBeNull();

    const button = screen.getByRole("button", { name: "Outside" });
    fireEvent.pointerDown(button);
    fireEvent.click(button);
    expect(outside).not.toHaveBeenCalled();
    flush();
    expect(trigger.getAttribute("aria-expanded")).toBe("false");

    fireEvent.pointerDown(trigger);
    fireEvent.click(trigger);
    flush();
    gate.open();
    await vi.dynamicImportSettled();
    const item = await screen.findByRole("menuitem", { name: "First item" });
    await waitFor(() => expect(document.activeElement).toBe(item));
  } finally {
    view.unmount();
    gate.open();
  }
});
