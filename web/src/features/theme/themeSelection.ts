import type { Theme } from "./types";

export type ThemeSelectionPatch = {
  themeId: string;
  windowVibrancy?: true;
};

/**
 * The settings written when a theme is picked. A theme whose look depends on
 * the see-through frame (`vibrancy.sidebar`) switches it on with the pick;
 * turning it off afterwards still sticks until another such theme is picked.
 */
export function themeSelectionPatch(
  id: string,
  theme: Theme | undefined,
  vibrancyOn: boolean,
): ThemeSelectionPatch {
  if (theme?.vibrancy?.sidebar && !vibrancyOn)
    return { themeId: id, windowVibrancy: true };
  return { themeId: id };
}
