import { App } from "@/app/App";
import { migratePalette } from "@/core/migratePalette";
import { render } from "@solidjs/web";
import { isTauri } from "@tauri-apps/api/core";

if (isTauri()) {
  void migratePalette().catch((error) =>
    console.error("Could not migrate palette and updater history", error),
  );
}

const root = document.getElementById("root");
if (root) render(() => <App />, root);
