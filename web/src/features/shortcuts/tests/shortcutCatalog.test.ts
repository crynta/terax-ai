import { describe, expect, it } from "vitest";
import { SHORTCUT_GROUPS, SHORTCUTS } from "../shortcutCatalog";

describe("shortcut catalog", () => {
  it("lists a settings group for every shortcut", () => {
    const groups = new Set(SHORTCUT_GROUPS);
    const hidden = SHORTCUTS.filter(
      (shortcut) => !groups.has(shortcut.group),
    ).map((shortcut) => shortcut.id);
    expect(hidden, "shortcuts hidden from the settings window").toEqual([]);
  });
});
