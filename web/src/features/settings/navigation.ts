import { createSignal, createContext, useContext } from "solid-js";
import type { PageId, SettingId } from "./catalog";

/** Opens a page, and a row on it. */
export const NavigateContext = createContext<
  (page: PageId, setting?: SettingId) => void
>(() => {});

export const useNavigate = () => useContext(NavigateContext);

/** The limits another window asked for. The row of Claude takes it once. */
export const [limitsAsked, askLimits] = createSignal(false, {
  // A new settings window reads its link while it is being built.
  ownedWrite: true,
});
