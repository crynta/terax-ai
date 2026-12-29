import { afterEach, expect, it, vi } from "vitest";
import { placeOf } from "../../lib/target";

afterEach(() => document.body.replaceChildren());

function add(html: string) {
  document.body.innerHTML = html;
  return document.body.querySelector("[data-it]") as HTMLElement;
}

it("types into the terminal that had the keyboard", () => {
  const terminal = vi.fn(() => true);
  const input = add(
    '<div data-terminal-drop-leaf="1"><textarea data-it></textarea></div>',
  );
  expect(placeOf(input, { typeText: terminal }).write("hello")).toBe(true);
  expect(terminal).toHaveBeenCalledWith("hello ");
  expect((input as HTMLTextAreaElement).value).toBe("");
  terminal.mockReturnValue(false);
  expect(placeOf(input, { typeText: terminal }).write("hello")).toBe(false);
});

it("takes the terminal in front from a list, a button or the palette", () => {
  const terminal = vi.fn(() => true);
  placeOf(add("<button data-it></button>"), { typeText: terminal }).write("a");
  placeOf(add('<div role="dialog"><input data-it></div>'), {
    typeText: terminal,
  }).write("b");
  placeOf(null, { typeText: terminal }).write("c");
  expect(terminal).toHaveBeenCalledTimes(3);
  expect(placeOf(null, undefined).write("d")).toBe(false);
});

it("writes at the cursor of a text field and tells the app", () => {
  const field = add(
    "<textarea data-it>Fix now</textarea>",
  ) as HTMLTextAreaElement;
  field.setSelectionRange(3, 3);
  const input = vi.fn();
  field.addEventListener("input", input);
  expect(placeOf(field, undefined).write("this")).toBe(true);
  expect(field.value).toBe("Fix this now");
  expect(input).toHaveBeenCalledOnce();
});

it("leaves a field alone that is gone or shows another draft", () => {
  const field = add('<textarea data-it data-draft="one"></textarea>');
  const target = placeOf(field, undefined).write;
  field.dataset.draft = "two";
  expect(target("words")).toBe(false);
  field.dataset.draft = "one";
  field.remove();
  expect(target("words")).toBe(false);
});

it("names the terminal, where Claude may listen, and never a text field", () => {
  const terminal = { typeText: () => true, ptyId: 7 };
  expect(placeOf(null, terminal).pty).toBe(7);
  expect(placeOf(add("<textarea data-it></textarea>"), terminal).pty).toBe(
    undefined,
  );
});
