import { resolve } from "node:path";

export function ghosttyWasmPath(artifact: string): string {
  return resolve(
    import.meta.dirname,
    "../../../../../packages/ghostty-core/adapted",
    artifact,
  );
}
