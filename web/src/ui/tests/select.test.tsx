import { Select } from "@/ui/select";
import { quietSolid } from "@/ui/tests/quietSolid";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { expect, it, vi } from "vitest";

it("opens, navigates, commits and dismisses a modal select", async () => {
  await quietSolid(async () => {
    const change = vi.fn();
    const scrollTo = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    const view = render(() => {
      const [value, setValue] = createSignal("Alpha");
      return (
        <>
          <button type="button">Outside</button>
          <Select
            label="Choice"
            value={value()}
            options={[
              { value: "Alpha", label: "Alpha" },
              { value: "Bravo", label: "Bravo" },
              { value: "Charlie", label: "Charlie" },
            ]}
            onChange={(option) => {
              change(option);
              setValue(option);
            }}
          />
        </>
      );
    });
    const trigger = screen.getByRole("button", { name: /Choice/ });
    const outside = screen.getByRole("button", { name: "Outside" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    flush();
    await vi.dynamicImportSettled();
    flush();
    const alpha = screen.getByRole("option", { name: "Alpha" });
    await vi.waitFor(() => expect(document.activeElement).toBe(alpha));
    fireEvent.keyDown(alpha, { key: "ArrowDown" });
    await vi.waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByRole("option", { name: "Bravo" }),
      ),
    );
    fireEvent.keyDown(screen.getByRole("option", { name: "Bravo" }), {
      key: "Enter",
    });
    await vi.waitFor(() => expect(change).toHaveBeenLastCalledWith("Bravo"));
    await vi.waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
    await vi.waitFor(() => expect(document.activeElement).toBe(trigger));

    fireEvent.click(trigger);
    fireEvent.keyDown(await screen.findByRole("listbox"), { key: "Escape" });
    await vi.waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());

    fireEvent.keyDown(trigger, { key: "Enter" });
    await screen.findByRole("listbox");
    await new Promise((resolve) => setTimeout(resolve, 0));
    fireEvent.pointerDown(outside, { button: 0, pointerType: "mouse" });
    await vi.waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());

    fireEvent.keyDown(trigger, { key: "Enter" });
    await screen.findByRole("listbox");
    view.unmount();
    flush();
    expect(screen.queryByRole("listbox")).toBeNull();
    scrollTo.mockRestore();
  });
});

it("constrains long option lists to the viewport and truncates long labels", async () => {
  await quietSolid(async () => {
    const scrollTo = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    Object.defineProperty(document.documentElement, "clientWidth", {
      configurable: true,
      value: 800,
    });
    Object.defineProperty(document.documentElement, "clientHeight", {
      configurable: true,
      value: 420,
    });
    const longLabel = `Very long option label ${"x".repeat(160)}`;
    const view = render(() => (
      <Select
        label="Choice"
        value="option-0"
        options={Array.from({ length: 11 }, (_, index) => ({
          value: `option-${index}`,
          label: index === 0 ? longLabel : `Option ${index}`,
        }))}
        onChange={() => {}}
      />
    ));
    fireEvent.click(screen.getByRole("button", { name: /Choice/ }));
    flush();
    await vi.dynamicImportSettled();
    flush();
    await screen.findByRole("listbox");
    const positioner = document.querySelector<HTMLElement>(
      "[data-popper-positioner]",
    );
    await vi.waitFor(() => {
      expect(positioner?.getAttribute("style")).toMatch(/max-(size|width)/);
    });
    const content = document.querySelector<HTMLElement>(
      "[data-slot=select-content]",
    );
    expect(content?.className).toContain(
      "max-w-(--kb-popper-content-available-width)",
    );
    const optionLabel = document.querySelector<HTMLElement>(
      "[data-slot=select-item] [id$='-label']",
    );
    expect(optionLabel?.textContent).toBe(longLabel);
    expect(optionLabel?.className).toContain("truncate");
    expect(optionLabel?.className).toContain("min-w-0");
    view.unmount();
    scrollTo.mockRestore();
  });
});
