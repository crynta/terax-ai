import * as Tabs from "@kobalte/core/tabs";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { expect, it, vi } from "vitest";
import { quietSolid } from "@/ui/tests/quietSolid";

it("moves focus and activates tabs with arrow, Home, End and pointer", async () => {
  await quietSolid(async () => {
    const view = render(() => (
      <Tabs.Root defaultValue="one">
        <Tabs.List aria-label="Sections">
          <Tabs.Trigger value="one">One</Tabs.Trigger>
          <Tabs.Trigger value="two">Two</Tabs.Trigger>
          <Tabs.Trigger value="three">Three</Tabs.Trigger>
        </Tabs.List>
        <Tabs.Content value="one">First panel</Tabs.Content>
        <Tabs.Content value="two">Second panel</Tabs.Content>
        <Tabs.Content value="three">Third panel</Tabs.Content>
      </Tabs.Root>
    ));
    const first = screen.getByRole("tab", { name: "One" });
    const second = screen.getByRole("tab", { name: "Two" });
    const third = screen.getByRole("tab", { name: "Three" });
    async function selected(tab: HTMLElement, panel: string) {
      await vi.waitFor(() => {
        expect(tab.getAttribute("aria-selected")).toBe("true");
        expect(screen.getByRole("tabpanel").textContent).toBe(panel);
      });
    }
    await selected(first, "First panel");
    first.focus();
    fireEvent.keyDown(first, { key: "ArrowRight" });
    await selected(second, "Second panel");
    expect(document.activeElement).toBe(second);
    fireEvent.keyDown(second, { key: "End" });
    await selected(third, "Third panel");
    fireEvent.keyDown(third, { key: "Home" });
    await selected(first, "First panel");
    fireEvent.pointerDown(third, { pointerType: "mouse", button: 0 });
    fireEvent.pointerUp(third, { pointerType: "mouse", button: 0 });
    third.click();
    await selected(third, "Third panel");
    view.unmount();
  });
});
