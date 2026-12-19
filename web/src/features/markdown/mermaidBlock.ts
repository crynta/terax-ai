import { cn } from "@/core/utils";

let seq = 0;
// mermaid.render keeps global state, so renders run one at a time.
let queue: Promise<unknown> = Promise.resolve();

async function renderSvg(source: string, dark: boolean) {
  const { default: mermaid } = await import("mermaid");
  // `strict` sanitizes the SVG and disables click handlers in diagrams.
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: "strict",
    theme: dark ? "dark" : "default",
  });
  const id = `terax-mermaid-${seq++}`;
  try {
    return (await mermaid.render(id, source)).svg;
  } finally {
    // A failed render leaves its scratch element in <body>.
    document.getElementById(`d${id}`)?.remove();
  }
}

/** Diagram card for a ```mermaid fence. Shows the source until the SVG is ready or if it fails. */
export function mermaidBlock(source: string, signal: AbortSignal) {
  const card = document.createElement("div");
  card.className = "not-prose my-2 overflow-x-auto rounded-lg border border-border/50 bg-muted/30 p-3";
  const pre = document.createElement("pre");
  pre.className = "m-0 font-mono text-[11.5px] leading-relaxed text-foreground";
  pre.textContent = source;
  card.append(pre);

  const dark = document.documentElement.classList.contains("dark");
  const run = queue.then(() => (signal.aborted ? null : renderSvg(source, dark)));
  queue = run.catch(() => {});
  run
    .then((svg) => {
      if (svg === null || signal.aborted) return;
      const diagram = document.createElement("div");
      diagram.className = "flex justify-center [&>svg]:h-auto [&>svg]:max-w-full";
      diagram.innerHTML = svg;
      card.replaceChildren(diagram);
    })
    .catch((error: unknown) => {
      if (signal.aborted) return;
      const message = document.createElement("p");
      message.className = cn("mb-2 text-xs text-destructive");
      message.textContent = `Mermaid error: ${error instanceof Error ? error.message : String(error)}`;
      card.prepend(message);
    });
  return card;
}
