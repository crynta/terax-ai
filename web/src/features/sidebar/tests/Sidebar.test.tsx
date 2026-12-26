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

const frame = () =>
  new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));

function panels(leave?: () => void) {
  let controller!: ReturnType<typeof createSidebar>;
  const ui = render(() => {
    controller = createSidebar(leave);
    return (
      <Sidebar
        controller={controller}
        renderView={(view) => (
          <div>
            <button type="button">Refresh</button>
            <button type="button" data-row="">
              {view} list
            </button>
          </div>
        )}
      >
        <button type="button">Pane</button>
      </Sidebar>
    );
  });
  return { ui, controller, button: (name: string) => ui.getByText(name) };
}

it("goes to the list of a view, and the second time everything is as before", async () => {
  localStorage.setItem("terax.sidebar.collapsed", "1");
  localStorage.setItem("terax.sidebar.view", "agents");
  const { controller, button } = panels();
  await Promise.resolve();
  flush();
  button("Pane").focus();
  for (const view of ["explorer", "source-control", "agents"] as const) {
    controller.goTo(view);
    flush();
    await frame();
    expect(document.activeElement).toBe(button(`${view} list`));
    controller.goTo(view);
    flush();
    expect(document.activeElement).toBe(button("Pane"));
    expect(controller.collapsed()).toBe(true);
  }
});

it("stays open when it was open before", async () => {
  const { controller, button } = panels();
  await Promise.resolve();
  flush();
  button("Pane").focus();
  controller.goTo("source-control");
  flush();
  await frame();
  controller.goTo("source-control");
  flush();
  expect(document.activeElement).toBe(button("Pane"));
  expect(controller.collapsed()).toBe(false);
});

it("waits for the rows of a list that still loads", async () => {
  let controller!: ReturnType<typeof createSidebar>;
  const ui = render(() => {
    controller = createSidebar();
    return (
      <Sidebar
        controller={controller}
        renderView={() => <div role="tree" tabindex={0} />}
      >
        <button type="button">Pane</button>
      </Sidebar>
    );
  });
  await Promise.resolve();
  flush();
  const pane = ui.getByText("Pane");
  const tree = ui.getByRole("tree");
  pane.focus();
  controller.goTo("explorer");
  await frame();
  expect(document.activeElement).toBe(pane);
  const row = document.createElement("div");
  row.setAttribute("role", "treeitem");
  tree.append(row);
  await frame();
  expect(document.activeElement).toBe(tree);
});

it("gives the keyboard back on Escape and when it closes", async () => {
  const leave = vi.fn();
  const { controller, button } = panels(leave);
  await Promise.resolve();
  flush();
  button("Refresh").focus();
  fireEvent.keyDown(button("Refresh"), { key: "Escape" });
  expect(leave).toHaveBeenCalledTimes(1);

  button("Pane").focus();
  controller.goTo("explorer");
  await frame();
  fireEvent.keyDown(button("explorer list"), { key: "Escape" });
  expect(document.activeElement).toBe(button("Pane"));

  button("Refresh").focus();
  controller.toggle();
  flush();
  expect(leave).toHaveBeenCalledTimes(2);
});

it("restores Agents, whose tab counts nothing because the bell does", async () => {
  localStorage.setItem("terax.sidebar.view", "agents");
  const ui = render(() => (
    <Sidebar
      controller={createSidebar()}
      changedCount={120}
      renderView={(view) => <div data-testid="view">{view}</div>}
    >
      <div>Workspace</div>
    </Sidebar>
  ));
  await Promise.resolve();
  flush();
  expect(ui.getByTestId("view").textContent).toBe("agents");
  expect(ui.getByRole("button", { name: "Agents" }).textContent).toBe("Agents");
  expect(ui.getByRole("button", { name: "Git" }).textContent).toBe("Git99+");
});
