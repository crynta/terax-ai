export const THEME_EDIT_EVENT = "terax://theme-edit";
export type ThemeEditRequest =
  | { action: "create" }
  | { action: "edit"; id: string };
