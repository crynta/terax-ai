import {
  MenuActions,
  MenuItem,
  MenuLabel,
  MenuSeparator,
} from "@/ui/menu-items";
import { DropdownMenu, MenuPopup, type MenuAnchor } from "@/ui/menu-popup";
import { quietSolid } from "@/ui/tests/quietSolid";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

afterEach(() => {
  cleanup();
  flush();
});

function Actions(props: {
  select?: (action: string) => void;
  outside?: () => void;
}) {
  return (
    <>
      <button type="button" onClick={props.outside}>
        Outside
      </button>
      <DropdownMenu
        trigger={(trigger) => (
          <button
            id={trigger.triggerId}
            type="button"
            onClick={trigger.toggle}
            onKeyDown={trigger.onKeyDown}
            aria-haspopup="menu"
            aria-expanded={trigger.open() ? "true" : "false"}
            aria-controls={trigger.open() ? trigger.id : undefined}
          >
            Actions
          </button>
        )}
      >
        {() => (
          <>
            <MenuLabel>Options</MenuLabel>
            <MenuItem onSelect={() => props.select?.("Alpha")}>Alpha</MenuItem>
            <MenuItem disabled>Blocked</MenuItem>
            <MenuItem kind="checkbox" checked keepOpen>
              Bravo
            </MenuItem>
            <MenuSeparator />
            <MenuItem kind="radio" checked={false}>
              Delta
            </MenuItem>
            <MenuActions
              actions={() => [
                {
                  label: "More",
                  submenu: [
                    { label: "Unavailable", disabled: true },
                    {
                      label: "Charlie",
                      select: () => props.select?.("Charlie"),
                    },
                  ],
                },
              ]}
            />
          </>
        )}
      </DropdownMenu>
    </>
  );
}

it("roves all enabled item roles and selects from the keyboard", async () => {
  await quietSolid(async () => {
    const select = vi.fn();
    render(() => <Actions select={select} />);
    const trigger = screen.getByRole("button", { name: "Actions" });
    fireEvent.keyDown(trigger, { key: "ArrowUp" });
    const menu = await screen.findByRole("menu", { name: "Actions" });
    const alpha = screen.getByRole("menuitem", { name: "Alpha" });
    const bravo = screen.getByRole("menuitemcheckbox", { name: "Bravo" });
    const delta = screen.getByRole("menuitemradio", { name: "Delta" });
    const more = screen.getByRole("menuitem", { name: "More" });
    expect(menu.getAttribute("aria-orientation")).toBe("vertical");
    expect(bravo.getAttribute("aria-checked")).toBe("true");
    expect(delta.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByRole("separator").isConnected).toBe(true);
    expect(document.activeElement).toBe(more);
    fireEvent.keyDown(more, { key: "Home" });
    expect(document.activeElement).toBe(alpha);
    fireEvent.keyDown(alpha, { key: "ArrowDown" });
    expect(document.activeElement).toBe(bravo);
    fireEvent.keyDown(bravo, { key: " " });
    expect(menu.isConnected).toBe(true);
    fireEvent.keyDown(bravo, { key: "d" });
    expect(document.activeElement).toBe(delta);
    fireEvent.keyDown(delta, { key: "a" });
    fireEvent.keyDown(delta, { key: "Home" });
    fireEvent.keyDown(alpha, { key: "Enter" });
    expect(select).toHaveBeenCalledWith("Alpha");
    await vi.waitFor(() => expect(document.activeElement).toBe(trigger));
    expect(screen.queryByRole("menu")).toBeNull();
    expect(menu.hasAttribute("inert")).toBe(true);
    fireEvent.animationEnd(menu);
    await vi.waitFor(() => expect(menu.isConnected).toBe(false));
  });
});

it("opens a submenu by keyboard or pointer and returns focus with ArrowLeft and Escape", async () => {
  await quietSolid(async () => {
    const select = vi.fn();
    render(() => <Actions select={select} />);
    const trigger = screen.getByRole("button", { name: "Actions" });
    fireEvent.click(trigger);
    const menu = await screen.findByRole("menu", { name: "Actions" });
    fireEvent.keyDown(menu, { key: "End" });
    const more = screen.getByRole("menuitem", { name: "More" });
    fireEvent.keyDown(more, { key: "ArrowRight" });
    const charlie = await screen.findByRole("menuitem", { name: "Charlie" });
    expect(document.activeElement).toBe(charlie);
    expect(screen.getByRole("menu", { name: "More" }).isConnected).toBe(true);
    fireEvent.keyDown(charlie, { key: "ArrowLeft" });
    await vi.waitFor(() => expect(document.activeElement).toBe(more));
    expect(screen.queryByRole("menu", { name: "More" })).toBeNull();

    fireEvent.pointerMove(more, { pointerType: "mouse" });
    await screen.findByRole("menu", { name: "More" });
    expect(document.activeElement).toBe(more);
    fireEvent.keyDown(more, { key: "ArrowRight" });
    const reentered = screen.getByRole("menuitem", { name: "Charlie" });
    expect(document.activeElement).toBe(reentered);
    fireEvent.keyDown(reentered, { key: "Escape" });
    expect(document.activeElement).toBe(trigger);
    await vi.waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(select).not.toHaveBeenCalled();
  });
});

it("dismisses on outside pointer without activating it and releases immediately on wheel, blur and Tab", async () => {
  await quietSolid(async () => {
    const clicked = vi.fn();
    render(() => <Actions outside={clicked} />);
    const trigger = screen.getByRole("button", { name: "Actions" });
    const outside = screen.getByRole("button", { name: "Outside" });
    fireEvent.click(trigger);
    await screen.findByRole("menu");
    fireEvent.pointerDown(outside, { button: 0 });
    fireEvent.click(outside);
    expect(clicked).not.toHaveBeenCalled();
    await vi.waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(document.activeElement).toBe(trigger);
    fireEvent.pointerDown(outside);
    fireEvent.click(outside);
    expect(clicked).toHaveBeenCalledOnce();

    fireEvent.click(trigger);
    await screen.findByRole("menu");
    fireEvent.wheel(outside);
    await vi.waitFor(() => expect(screen.queryByRole("menu")).toBeNull());

    fireEvent.click(trigger);
    await screen.findByRole("menu");
    outside.focus();
    await vi.waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    expect(document.activeElement).toBe(outside);

    fireEvent.click(trigger);
    await screen.findByRole("menu");
    fireEvent.blur(window);
    await vi.waitFor(() => expect(screen.queryByRole("menu")).toBeNull());

    fireEvent.click(trigger);
    const menu = await screen.findByRole("menu");
    fireEvent.keyDown(menu, { key: "Tab" });
    await vi.waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  });
});

it("flips and shifts anchored and context menus, and follows a moved trigger on resize", async () => {
  await quietSolid(async () => {
    const size = vi
      .spyOn(HTMLElement.prototype, "offsetWidth", "get")
      .mockReturnValue(200);
    const height = vi
      .spyOn(HTMLElement.prototype, "offsetHeight", "get")
      .mockReturnValue(150);
    try {
      render(() => {
        const [anchor, setAnchor] = createSignal<MenuAnchor>();
        return (
          <>
            <button
              type="button"
              onClick={(event) => setAnchor({ trigger: event.currentTarget })}
              onContextMenu={(event) => {
                event.preventDefault();
                setAnchor({
                  x: event.clientX,
                  y: event.clientY,
                  trigger: event.currentTarget,
                });
              }}
            >
              Edge
            </button>
            <MenuPopup anchor={anchor()} onClose={() => setAnchor(undefined)}>
              {() => <MenuItem>Open</MenuItem>}
            </MenuPopup>
          </>
        );
      });
      const trigger = screen.getByRole("button", { name: "Edge" });
      const rect = vi
        .spyOn(trigger, "getBoundingClientRect")
        .mockReturnValue(
          new DOMRect(window.innerWidth - 50, window.innerHeight - 80, 46, 20),
        );
      fireEvent.click(trigger);
      const menu = await screen.findByRole("menu", { name: "Edge" });
      expect(menu.getAttribute("data-side")).toBe("top");
      expect(menu.style.left).toBe(`${window.innerWidth - 204}px`);
      rect.mockReturnValue(new DOMRect(30, 60, 120, 25));
      fireEvent.resize(window);
      expect(menu.getAttribute("data-side")).toBe("bottom");
      expect(menu.style.left).toBe("30px");

      fireEvent.keyDown(menu, { key: "Escape" });
      flush();
      fireEvent.contextMenu(trigger, {
        clientX: window.innerWidth - 10,
        clientY: window.innerHeight - 10,
      });
      await vi.waitFor(() =>
        expect(menu.getAttribute("data-side")).toBe("left"),
      );
      expect(menu.style.top).toBe(`${window.innerHeight - 154}px`);
      expect(screen.getByRole("menu", { name: "Edge" })).toBe(menu);
    } finally {
      size.mockRestore();
      height.mockRestore();
    }
  });
});
