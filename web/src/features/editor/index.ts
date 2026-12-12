export type { CompletionRequest } from "./lib/autocomplete/prompt";

export async function resolveLanguage(path: string) {
  const editor = await import("./lib/languageResolver");
  return editor.resolveLanguage(path);
}
export type { InlineCompletionProvider } from "./inlineCompletion";
export { editorRegistry } from "./registry";
