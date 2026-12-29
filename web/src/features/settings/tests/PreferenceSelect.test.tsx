import { PreferenceSelect } from "@/features/settings/preferences/controls";
import { quietSolid } from "@/ui/tests/quietSolid";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { expect, it, vi } from "vitest";

it("keeps the user's latest selection through a superseded settings update", () =>
  quietSolid(async () => {
    const [saved, setSaved] = createSignal("Alpha");
    const writes: (() => void)[] = [];
    const scroll = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    const view = render(() => (
      <PreferenceSelect
        label="Mode"
        value={saved()}
        choices={[
          ["Alpha", "Alpha"],
          ["Bravo", "Bravo"],
        ]}
        onChange={() => new Promise<void>((resolve) => writes.push(resolve))}
      />
    ));
    const trigger = screen.getByRole("button", { name: "Mode Alpha" });
    async function select(name: string) {
      fireEvent.click(trigger);
      await vi.dynamicImportSettled();
      fireEvent.click(await screen.findByRole("option", { name }));
      await waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
    }
    await select("Bravo");
    await select("Alpha");
    expect(writes).toHaveLength(2);
    setSaved("Bravo");
    writes[0]();
    flush();
    await Promise.resolve();
    expect(trigger.textContent).toBe("Alpha");

    setSaved("Alpha");
    writes[1]();
    flush();
    await Promise.resolve();
    setSaved("Bravo");
    flush();
    expect(trigger.textContent).toBe("Bravo");
    view.unmount();
    scroll.mockRestore();
  }));
