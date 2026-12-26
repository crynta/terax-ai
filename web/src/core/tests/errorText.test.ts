import { errorText } from "@/core/errorText";
import { expect, it } from "vitest";

it.each([
  ["Permission denied (os error 13)", "Permission denied"],
  [new Error("Not a folder"), "Not a folder"],
  [
    "Error: /a: No such file or directory (os error 2)",
    "/a: No such file or directory",
  ],
  [{ kind: "", message: "Refused" }, "Refused"],
  [{ code: 4 }, '{"code":4}'],
  [undefined, "undefined"],
])("reads %o as a plain reason", (error, text) => {
  expect(errorText(error)).toBe(text);
});
