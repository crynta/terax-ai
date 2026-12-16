import { Slider } from "@/ui/Slider";
import { quietSolid } from "@/ui/tests/quietSolid";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

afterEach(cleanup);

it("keeps the native range, keyboard steps and read-out in sync without warnings", async () => {
  await quietSolid(async () => {
    const [saved, setSaved] = createSignal({ value: 0.5, revision: 0 });
    const change = vi.fn(async () => 1);
    const view = render(() => (
      <Slider
        label="Amount"
        min={0.2}
        max={1}
        step={0.01}
        value={saved().value}
        revision={saved().revision}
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

      setSaved({ value: 0.31, revision: 1 });
      flush();
      await Promise.resolve();
      setSaved({ value: 0.8, revision: 2 });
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
    const change = vi.fn<() => Promise<number>>();
    const view = render(() => (
      <Slider
        label="Amount"
        min={0}
        max={100}
        step={1}
        value={20}
        revision={0}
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
      change.mockResolvedValueOnce(1);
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
it("preserves newer slider input when older revisions arrive even after acknowledgement", async () => {
  const [saved, setSaved] = createSignal({ value: 20, revision: 0 });
  const acknowledge: ((revision: number) => void)[] = [];
  const change = vi.fn(
    () =>
      new Promise<number>((resolve) => {
        acknowledge.push(resolve);
      }),
  );
  render(() => (
    <Slider
      label="Amount"
      min={0}
      max={100}
      step={1}
      value={saved().value}
      revision={saved().revision}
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
  acknowledge[0](1);
  await Promise.resolve();
  setSaved({ value: 21, revision: 1 });
  flush();
  const afterAck = input.valueAsNumber;
  fireEvent.keyDown(input, { key: "ArrowRight" });
  flush();
  expect({ afterAck, edits: change.mock.calls.flat() }).toEqual({
    afterAck: 22,
    edits: [21, 22, 23],
  });
  acknowledge[2](3);
  acknowledge[1](2);
  await Promise.resolve();
  setSaved({ value: 22, revision: 2 });
  flush();
  expect(input.valueAsNumber).toBe(23);

  setSaved({ value: 23, revision: 3 });
  flush();
  setSaved({ value: 30, revision: 4 });
  flush();
  expect(input.valueAsNumber).toBe(30);
});

it.each([
  { arrivesBeforeAck: true, supersedingValue: 30 },
  { arrivesBeforeAck: false, supersedingValue: 20 },
])(
  "releases the slider to superseding value $supersedingValue (arrived before acknowledgement: $arrivesBeforeAck)",
  async ({ arrivesBeforeAck, supersedingValue }) => {
    const [saved, setSaved] = createSignal({ value: 20, revision: 0 });
    let acknowledge!: (revision: number) => void;
    const promise = new Promise<number>((resolve) => {
      acknowledge = resolve;
    });
    const change = vi.fn(() => promise);
    render(() => (
      <Slider
        label="Amount"
        min={0}
        max={100}
        step={1}
        value={saved().value}
        revision={saved().revision}
        formatValue={String}
        onValueChange={change}
      />
    ));
    const input = screen.getByRole<HTMLInputElement>("slider");
    fireEvent.keyDown(input, { key: "ArrowRight" });
    flush();
    expect(change).toHaveBeenCalledExactlyOnceWith(21);

    const supersede = () => {
      setSaved({ value: supersedingValue, revision: 2 });
      flush();
    };
    if (arrivesBeforeAck) supersede();
    expect(input.valueAsNumber).toBe(21);
    acknowledge(1);
    await promise;
    flush();
    if (!arrivesBeforeAck) {
      expect(input.valueAsNumber).toBe(21);
      supersede();
    }

    expect(input.valueAsNumber).toBe(supersedingValue);
    expect(input.getAttribute("aria-valuetext")).toBe(String(supersedingValue));
    setSaved({ value: 40, revision: 3 });
    flush();
    expect(input.valueAsNumber).toBe(40);
  },
);
