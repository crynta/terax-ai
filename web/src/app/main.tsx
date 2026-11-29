import "@shared/styles/globals.css";
import { App } from "@/app/App";
import { ThemeProvider } from "@/features/theme/ThemeProvider";
import { Toaster } from "@/ui/sonner";
import { render } from "@solidjs/web";

const root = document.getElementById("root");
if (root)
  render(
    () => (
      <ThemeProvider mainWindow>
        <App />
        <Toaster position="bottom-right" />
      </ThemeProvider>
    ),
    root,
  );
