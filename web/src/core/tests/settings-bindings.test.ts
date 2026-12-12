import { expectTypeOf, it } from "vitest";
import type { commands } from "../bindings";

type SettingsInput = Parameters<typeof commands.settingsUpdate>[0];
type ThemeInput = Parameters<typeof commands.themesCustomSave>[0];
type Empty = Record<PropertyKey, never>;

it("allows omission of numeric settings and null only for clearable fields", () => {
  type Numbers = Pick<
    SettingsInput,
    | "backgroundOpacity"
    | "openaiCompatibleContextLimit"
    | "terminalLetterSpacing"
    | "terminalFontSize"
    | "terminalScrollSpeed"
    | "zoomLevel"
  >;
  expectTypeOf<Numbers[keyof Numbers]>().toEqualTypeOf<number | undefined>();
  expectTypeOf<{
    showHidden: true;
    backgroundImageId: null;
  }>().toExtend<SettingsInput>();
  expectTypeOf<{
    showHidden: true;
    backgroundOpacity: null;
  }>().not.toExtend<SettingsInput>();
});

it("requires a variant and accepts partial, non-null theme values", () => {
  type Variants = ThemeInput["variants"];
  expectTypeOf<{ dark: Empty }>().toExtend<Variants>();
  expectTypeOf<{ light: Empty; dark: Empty }>().toExtend<Variants>();
  expectTypeOf<Empty>().not.toExtend<Variants>();
  expectTypeOf<{ dark: Empty; light: null }>().not.toExtend<Variants>();
  expectTypeOf<{
    dark: { colors: { background: null } };
  }>().not.toExtend<Variants>();
  expectTypeOf<{
    dark: { terminal: { fontSize: null } };
  }>().not.toExtend<Variants>();
});

it("retains optional colors, palettes and both variants in read results", () => {
  type Theme = NonNullable<
    Awaited<ReturnType<typeof commands.themesCustomGet>>
  >;
  expectTypeOf<{
    light: { colors: { background: string }; terminal: { fontSize: number } };
    dark: { colors: Empty; terminal: Empty };
  }>().toExtend<Theme["variants"]>();
});
