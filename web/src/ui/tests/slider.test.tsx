import { Slider } from "@/ui/Slider";
import { quietSolid } from "@/ui/tests/quietSolid";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { expect, it, vi } from "vitest";

it("keeps the native range, keyboard steps and read-out in sync without warnings", async () => {
  await quietSolid(async () => {
    const [saved, setSaved] = createSignal(0.5);
    const change = vi.fn(async () => {});
    const view = render(() => (
      <Slider
        label="Amount"
        min={0.2}
        max={1}
        step={0.01}
        value={saved()}
        formatValue={(value) => `${Math.round(value * 100)}%`}
        onValueChange={change}
      />
    ));

    try {
      const input = screen.getByRole<HTMLInputElement>("slider", {
        name: "Amount",
      });
      input.focus();

      const press = (key: string, value: number, shiftKey = false) => {
        fireEvent.keyDown(input, { key, shiftKey });
        flush();
        expect(input.valueAsNumber).toBe(value);
        expect(change).toHaveBeenLastCalledWith(value);
        const readout = `${Math.round(value * 100)}%`;
        expect(input.getAttribute("aria-valuetext")).toBe(readout);
        expect(screen.getByText(readout)).toBeTruthy();
      };

      press("ArrowRight", 0.51);
      press("ArrowUp", 0.52);
      press("ArrowLeft", 0.51);
      press("ArrowDown", 0.41, true);
      press("PageUp", 0.51);
      press("PageDown", 0.41);
      press("End", 1);
      press("Home", 0.2);
      fireEvent.keyDown(input, { key: "ArrowLeft" });
      expect(change).toHaveBeenCalledTimes(8);

      fireEvent.input(input, { target: { value: "0.31" } });
      flush();
      expect(change).toHaveBeenLastCalledWith(0.31);
      expect(screen.getByText("31%")).toBeTruthy();

      setSaved(0.31);
      flush();
      await Promise.resolve();
      setSaved(0.8);
      flush();
      expect(input.valueAsNumber).toBe(0.8);
      expect(screen.getByText("80%")).toBeTruthy();
    } finally {
      view.unmount();
    }
  });
});

it("restores the saved slider value after its latest update fails", async () => {
  await quietSolid(async () => {
    const change = vi.fn<() => Promise<void>>();
    const view = render(() => (
      <Slider
        label="Amount"
        min={0}
        max={100}
        step={1}
        value={20}
        formatValue={String}
        onValueChange={change}
      />
    ));
    try {
      const input = screen.getByRole<HTMLInputElement>("slider", {
        name: "Amount",
      });
      let rejectPrevious!: (error: Error) => void;
      change.mockReturnValueOnce(
        new Promise((_, reject) => {
          rejectPrevious = reject;
        }),
      );
      fireEvent.keyDown(input, { key: "ArrowRight" });
      flush();
      change.mockResolvedValueOnce(undefined);
      fireEvent.keyDown(input, { key: "ArrowRight" });
      flush();
      rejectPrevious(new Error("Earlier update failed"));
      await Promise.resolve();
      expect(input.valueAsNumber).toBe(22);

      change.mockRejectedValueOnce(new Error("Latest update failed"));
      fireEvent.keyDown(input, { key: "PageDown" });
      await Promise.resolve();
      flush();
      expect(input.valueAsNumber).toBe(20);
      expect(screen.getByText("20")).toBeTruthy();
    } finally {
      view.unmount();
    }
  });
});
it("preserves newer slider input after the prior settings revision arrives", async () => {
  const [saved, setSaved] = createSignal(20);
  const acknowledge: (() => void)[] = [];
  const change = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        acknowledge.push(resolve);
      }),
  );
  render(() => (
    <Slider
      label="Amount"
      min={0}
      max={100}
      step={1}
      value={saved()}
      formatValue={String}
      onValueChange={change}
    />
  ));
  const input = screen.getByRole<HTMLInputElement>("slider");
  fireEvent.keyDown(input, { key: "ArrowRight" });
  flush();
  fireEvent.keyDown(input, { key: "ArrowRight" });
  flush();
  expect(input.valueAsNumber).toBe(22);
  acknowledge[0]();
  await Promise.resolve();
  setSaved(21);
  flush();
  const afterAck = input.valueAsNumber;
  fireEvent.keyDown(input, { key: "ArrowRight" });
  flush();
  expect({ afterAck, edits: change.mock.calls.flat() }).toEqual({
    afterAck: 22,
    edits: [21, 22, 23],
  });
  acknowledge[2]();
  acknowledge[1]();
  await Promise.resolve();
  setSaved(22);
  flush();
  expect(input.valueAsNumber).toBe(23);

  setSaved(23);
  flush();
  setSaved(30);
  flush();
  expect(input.valueAsNumber).toBe(30);
});
