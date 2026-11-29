// Type-only imports in the shared editor themes and server presets.
declare module "@/modules/settings/store" {
  export type EditorThemeId = Exclude<
    import("@/core/bindings").EditorTheme,
    "auto"
  >;
  export type LspCustomServer = import("@/core/bindings").LspCustomServer;
}
