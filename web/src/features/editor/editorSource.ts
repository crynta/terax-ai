import { createMemo } from "solid-js";

export const SYNTAX_MAX_BYTES = 4 * 1024 * 1024;

export type EditorSource = {
  path: string;
  /** Size of the loaded version in bytes. */
  size: number;
  overrideLanguage?: string | null;
  /** A supplied extension may own language setup, e.g. an inline diff. */
  syntax?: boolean;
};

// Tab snapshots also change when a draft becomes dirty. Only a new path
// needs a new view, and only a new language key needs a grammar lookup.
export function createEditorSource(props: EditorSource) {
  const path = createMemo(() => props.path);
  const languagePath = createMemo(() => {
    if (props.syntax === false || props.size > SYNTAX_MAX_BYTES) return null;
    const override = props.overrideLanguage;
    return override ? `dummy.${override}` : path();
  });
  return { path, languagePath };
}
