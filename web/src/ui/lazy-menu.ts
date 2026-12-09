import { lazy } from "solid-js";

export type { MenuAction } from "@/ui/menu-surface";

export const MenuSurface = lazy(() => import("@/ui/menu-surface"), {
  export: "MenuSurface",
});
