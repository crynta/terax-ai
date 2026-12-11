import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, expect, it } from "vitest";
import { PaneContent } from "../PaneContent";

afterEach(cleanup);

it("recovers a failed panel in place while preserving its sibling", async () => {
  let failing = true;
  const registry = {
    explorer: () => {
      if (failing) throw new Error("Missing tree");
      return <div>Recovered files</div>;
    },
    chat: () => <textarea aria-label="Draft" />,
  };
  const ui = render(() => (
    <>
      <PaneContent
        content={{ kind: "explorer", visible: true }}
        registry={registry}
      />
      <PaneContent
        content={{ kind: "chat", visible: true }}
        registry={registry}
      />
    </>
  ));
  const draft = ui.getByRole("textbox");
  expect(ui.getByRole("alert").textContent).toContain("Missing tree");
  failing = false;
  fireEvent.click(ui.getByRole("button", { name: "Retry" }));
  await ui.findByText("Recovered files");
  expect(ui.getByRole("textbox")).toBe(draft);
});
