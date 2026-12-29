import { ReviewButton } from "@/features/statusbar/ReviewButton";
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";

afterEach(cleanup);

it("says how much has changed and opens the review", () => {
  const onToggle = vi.fn();
  const show = (added: number, removed: number) =>
    render(() => (
      <ReviewButton
        open={false}
        added={added}
        removed={removed}
        shortcut="⇧⌘R"
        onToggle={onToggle}
      />
    )).getByRole("button");
  const button = show(12_345, 6);
  expect(button.textContent).toBe("Review+12k−6");
  expect(button.getAttribute("aria-label")).toBe(
    "Review, 12345 lines added, 6 removed",
  );
  button.click();
  expect(onToggle).toHaveBeenCalledOnce();
  cleanup();
  const calm = show(0, 0);
  expect(calm.textContent).toBe("Review");
  expect(calm.getAttribute("aria-label")).toBe("Review");
});
