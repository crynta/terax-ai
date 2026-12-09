import { quietSolid } from "@/ui/tests/quietSolid";
import * as AlertDialog from "@kobalte/core/alert-dialog";
import * as Dialog from "@kobalte/core/dialog";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { expect, it, vi } from "vitest";

it.each([
  ["dialog", Dialog],
  ["alertdialog", AlertDialog],
] as const)(
  "gates Kobalte %s focus, dismissal and teardown",
  async (role, api) => {
    const scrollTo = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    try {
      await quietSolid(async () => {
        const {
          Root,
          Trigger,
          Portal,
          Overlay,
          Content,
          Title,
          Description,
          CloseButton,
        } = api;
        const confirm = vi.fn();
        const ui = render(() => (
          <Root>
            <Trigger>Open</Trigger>
            <Portal>
              <Overlay data-testid="overlay" />
              <Content>
                <Title>Confirmation</Title>
                <Description>Confirm the operation</Description>
                <CloseButton aria-label="Cancel">Cancel</CloseButton>
                <CloseButton aria-label="Confirm" onClick={confirm}>
                  Confirm
                </CloseButton>
              </Content>
            </Portal>
          </Root>
        ));
        const trigger = screen.getByRole("button", { name: "Open" });
        const modal = () => screen.queryByRole(role, { name: "Confirmation" });
        const cancel = () => screen.getByRole("button", { name: "Cancel" });
        const open = async () => {
          trigger.focus();
          fireEvent.click(trigger);
          flush();
          await waitFor(() => {
            expect(modal()).toBeTruthy();
            expect(document.activeElement).toBe(cancel());
          });
        };
        const closed = async () => {
          flush();
          await waitFor(() => {
            expect(modal()).toBeNull();
            expect(document.activeElement).toBe(trigger);
          });
        };
        try {
          await open();
          fireEvent.keyDown(cancel(), { key: "Tab", shiftKey: true });
          const action = screen.getByRole("button", { name: "Confirm" });
          expect(document.activeElement).toBe(action);
          fireEvent.click(action);
          await closed();
          expect(confirm).toHaveBeenCalledOnce();

          await open();
          fireEvent.keyDown(cancel(), { key: "Escape" });
          await closed();

          await open();
          await new Promise((resolve) => setTimeout(resolve, 0));
          fireEvent.pointerDown(screen.getByTestId("overlay"), {
            button: 0,
            pointerType: "mouse",
          });
          await closed();

          await open();
        } finally {
          ui.unmount();
          flush();
        }
        expect(modal()).toBeNull();
        expect(document.body.style.pointerEvents).toBe("");
      });
    } finally {
      scrollTo.mockRestore();
    }
  },
);
