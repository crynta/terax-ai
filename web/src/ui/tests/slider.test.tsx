import * as Slider from "@kobalte/core/slider";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { expect, it, vi } from "vitest";
import { quietSolid } from "@/ui/tests/quietSolid";

it("reproduces untracked reads in the published slider during keyboard use", async () => {
  await expect(
    quietSolid(async () => {
      const change = vi.fn();
      const view = render(() => (
        <Slider.Root
          minValue={0}
          maxValue={100}
          defaultValue={[20]}
          onChange={change}
        >
          <Slider.Track>
            <Slider.Fill />
          </Slider.Track>
          <Slider.Thumb aria-label="Amount" />
        </Slider.Root>
      ));
      const thumb = await screen.findByRole("slider", { name: "Amount" });
      thumb.focus();
      fireEvent.keyDown(thumb, { key: "ArrowRight" });
      await vi.waitFor(() =>
        expect(thumb.getAttribute("aria-valuenow")).toBe("21"),
      );
      fireEvent.keyDown(thumb, { key: "ArrowRight", shiftKey: true });
      await vi.waitFor(() =>
        expect(thumb.getAttribute("aria-valuenow")).toBe("31"),
      );
      fireEvent.keyDown(thumb, { key: "PageDown" });
      await vi.waitFor(() =>
        expect(thumb.getAttribute("aria-valuenow")).toBe("21"),
      );
      fireEvent.keyDown(thumb, { key: "End" });
      await vi.waitFor(() =>
        expect(thumb.getAttribute("aria-valuenow")).toBe("100"),
      );
      fireEvent.keyDown(thumb, { key: "Home" });
      await vi.waitFor(() => expect(change).toHaveBeenLastCalledWith([0]));
      view.unmount();
    }),
  ).rejects.toMatchObject({
    actual: expect.arrayContaining([
      expect.arrayContaining([
        expect.stringContaining("STRICT_READ_UNTRACKED"),
      ]),
    ]),
  });
});
