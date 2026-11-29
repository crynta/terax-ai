import "@shared/styles/globals.css";
import { App } from "@/app/App";
import { ThemeProvider } from "@/features/theme/ThemeProvider";
import { Toaster } from "@/ui/sonner";
import { render } from "@solidjs/web";

const root = document.getElementById("settings-root");
if (root)
  render(
    () => (
      <ThemeProvider>
        <App />
        <Toaster position="bottom-right" />
      </ThemeProvider>
    ),
    root,
  );
