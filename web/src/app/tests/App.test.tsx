import { App } from "@/app/App";
import { cleanup, render } from "@solidjs/testing-library";
import { createSignal, flush, onCleanup } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

afterEach(cleanup);

it("renders the empty shell and flushes updates before cleanup", () => {
  const [status, setStatus] = createSignal("mounted");
  const disposed = vi.fn();
  const { container, unmount } = render(() => {
    onCleanup(disposed);
    return (
      <>
        <App />
        <output>{status()}</output>
      </>
    );
  });

  expect(container.children).toHaveLength(1);
  expect(container.textContent).toBe("mounted");
  setStatus("updated");
  flush();
  expect(container.textContent).toBe("updated");
  unmount();
  expect(container.textContent).toBe("");
  expect(disposed).toHaveBeenCalledOnce();
});
