import { createContext, useContext } from "react";

/** Settings render either in their own window or as a main-window tab; window
 *  actions (hiding to reveal the editor) only apply to the former. */
const SettingsEmbeddedContext = createContext(false);

export const SettingsEmbeddedProvider = SettingsEmbeddedContext.Provider;

export function useSettingsEmbedded(): boolean {
  return useContext(SettingsEmbeddedContext);
}
