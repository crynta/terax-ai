import { createSidebar, Sidebar } from "@/features/sidebar/Sidebar";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1000);
  localStorage.clear();
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

it("restores persisted view, collapse and width; saves only user width changes", async () => {
  vi.useFakeTimers();
  localStorage.setItem("terax.sidebar.width", "310");
  localStorage.setItem("terax.sidebar.collapsed", "1");
  localStorage.setItem("terax.sidebar.view", "source-control");
  let controller!: ReturnType<typeof createSidebar>;
  const ui = render(() => {
    controller = createSidebar();
    return (
      <Sidebar
        controller={controller}
        changedCount={3}
        renderView={(view) => <div data-testid="view">{view}</div>}
      >
        <div>Workspace</div>
      </Sidebar>
    );
  });
  await Promise.resolve();
  flush();
  const separator = ui.getByRole("separator");
  expect(separator.getAttribute("aria-valuenow")).toBe("0");
  expect(
    ui
      .getByTestId("view")
      .closest("[aria-hidden]")
      ?.getAttribute("aria-hidden"),
  ).toBe("true");
  controller.toggle();
  flush();
  expect(ui.getByTestId("view").textContent).toBe("source-control");
  expect(separator.getAttribute("aria-valuenow")).toBe("31");
  expect(localStorage.getItem("terax.sidebar.collapsed")).toBe("0");

  fireEvent.keyDown(separator, { key: "End" });
  flush();
  expect(separator.getAttribute("aria-valuenow")).toBe("48");
  expect(localStorage.getItem("terax.sidebar.width")).toBe("310");
  await vi.advanceTimersByTimeAsync(200);
  expect(localStorage.getItem("terax.sidebar.width")).toBe("480");

  fireEvent.click(ui.getByRole("button", { name: "Files" }));
  flush();
  expect(localStorage.getItem("terax.sidebar.view")).toBe("explorer");

  controller.toggle();
  flush();
  await vi.advanceTimersByTimeAsync(200);
  expect(localStorage.getItem("terax.sidebar.collapsed")).toBe("1");
  expect(localStorage.getItem("terax.sidebar.width")).toBe("480");
});

it("reveals Files and restores the preceding focus on repeated explorer focus", async () => {
  localStorage.setItem("terax.sidebar.collapsed", "1");
  localStorage.setItem("terax.sidebar.view", "source-control");
  let explorer!: HTMLButtonElement;
  let controller!: ReturnType<typeof createSidebar>;
  const ui = render(() => {
    controller = createSidebar(() => ({
      focus: () => explorer.focus(),
      isFocused: () => document.activeElement === explorer,
    }));
    return (
      <Sidebar
        controller={controller}
        renderView={(view) =>
          view === "explorer" ? (
            <button ref={explorer} type="button">
              Explorer
            </button>
          ) : (
            <div>Git panel</div>
          )
        }
      >
        <button type="button">Pane</button>
      </Sidebar>
    );
  });
  await Promise.resolve();
  flush();
  const pane = ui.getByRole("button", { name: "Pane" });
  pane.focus();
  controller.toggleExplorerFocus();
  flush();
  await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
  expect(document.activeElement).toBe(
    ui.getByRole("button", { name: "Explorer" }),
  );
  controller.toggleExplorerFocus();
  expect(document.activeElement).toBe(pane);
});
