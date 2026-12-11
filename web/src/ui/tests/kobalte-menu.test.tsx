import { quietSolid } from "@/ui/tests/quietSolid";
import * as Context from "@kobalte/core/context-menu";
import * as Dropdown from "@kobalte/core/dropdown-menu";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { expect, it, vi } from "vitest";

for (const kind of ["context", "dropdown"] as const) {
  it(`opens, navigates, selects, dismisses and disposes a Kobalte ${kind} menu`, async () => {
    await quietSolid(async () => {
      const selected = vi.fn();
      const scrollTo = vi
        .spyOn(window, "scrollTo")
        .mockImplementation(() => {});
      const view = render(
        () => (
          <>
            <button type="button">Outside</button>
            {kind === "context" ? (
              <Context.Root>
                <Context.Trigger as="button" type="button">
                  Open menu
                </Context.Trigger>
                <Context.Portal>
                  <Context.Content aria-label="Actions">
                    <Context.Item>Alpha</Context.Item>
                    <Context.Item disabled>Blocked</Context.Item>
                    <Context.Item onSelect={selected}>Beta</Context.Item>
                  </Context.Content>
                </Context.Portal>
              </Context.Root>
            ) : (
              <Dropdown.Root>
                <Dropdown.Trigger>Open menu</Dropdown.Trigger>
                <Dropdown.Portal>
                  <Dropdown.Content aria-label="Actions">
                    <Dropdown.Item>Alpha</Dropdown.Item>
                    <Dropdown.Item disabled>Blocked</Dropdown.Item>
                    <Dropdown.Item onSelect={selected}>Beta</Dropdown.Item>
                  </Dropdown.Content>
                </Dropdown.Portal>
              </Dropdown.Root>
            )}
          </>
        ),
        { baseElement: document.body },
      );
      const trigger = screen.getByRole("button", { name: "Open menu" });
      const outside = screen.getByRole("button", { name: "Outside" });
      const open = async () => {
        if (kind === "context") {
          fireEvent.contextMenu(trigger, {
            button: 2,
            clientX: 24,
            clientY: 32,
          });
        } else {
          fireEvent.pointerDown(trigger, { button: 0, pointerType: "mouse" });
        }
        flush();
        return await screen.findByRole("menu");
      };
      const closed = async () => {
        await waitFor(() => {
          flush();
          expect(screen.queryByRole("menu")).toBeNull();
        });
      };

      try {
        trigger.focus();
        const menu = await open();
        const alpha = screen.getByRole("menuitem", { name: "Alpha" });
        const beta = screen.getByRole("menuitem", { name: "Beta" });
        await waitFor(() => expect(document.activeElement).toBe(menu));
        fireEvent.keyDown(menu, { key: "ArrowDown" });
        flush();
        await waitFor(() => expect(document.activeElement).toBe(alpha));
        fireEvent.keyDown(alpha, { key: "ArrowDown" });
        flush();
        await waitFor(() => expect(document.activeElement).toBe(beta));
        fireEvent.keyDown(beta, { key: "a" });
        flush();
        await waitFor(() => expect(document.activeElement).toBe(alpha));
        fireEvent.keyDown(alpha, { key: "ArrowDown" });
        flush();
        await waitFor(() => expect(document.activeElement).toBe(beta));
        fireEvent.keyDown(beta, { key: "Enter" });
        flush();
        expect(selected).toHaveBeenCalledOnce();
        await closed();
        await waitFor(() => expect(document.activeElement).toBe(trigger));

        fireEvent.keyDown(await open(), { key: "Escape" });
        await closed();

        await open();
        expect(getComputedStyle(outside).pointerEvents).toBe("none");
        await new Promise((resolve) => setTimeout(resolve, 0));
        fireEvent.pointerDown(outside, { button: 0, pointerType: "mouse" });
        fireEvent.pointerUp(outside, { button: 0, pointerType: "mouse" });

        await closed();

        await open();
      } finally {
        view.unmount();
        flush();
        scrollTo.mockRestore();
      }
      expect(screen.queryByRole("menu")).toBeNull();
    });
  });
}
