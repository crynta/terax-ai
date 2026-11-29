import "@shared/styles/globals.css";
import { ThemeProvider } from "@/features/theme/ThemeProvider";
import { Toaster } from "@/ui/sonner";
import { render } from "@solidjs/web";

const root = document.getElementById("settings-root");
if (root)
  render(
    () => (
      <ThemeProvider>
        <Toaster position="bottom-right" />
      </ThemeProvider>
    ),
    root,
  );
