export function downloadBlob(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  link.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export async function downloadImage(
  image: HTMLImageElement,
  signal: AbortSignal,
  path?: string,
) {
  const url = image.getAttribute("src");
  if (!url) return;
  try {
    const result = await fetch(url, { signal });
    if (!result.ok) return;
    const blob = await result.blob();
    if (signal.aborted) return;
    const extension = blob.type.split("/")[1]?.replace("+xml", "") || "png";
    const name =
      path?.split(/[\\/]/).pop() ||
      `${image.alt.replace(/[/\\:*?"<>|]/g, "") || "image"}.${extension}`;
    downloadBlob(blob, name);
  } catch {
    // Some webviews allow displaying native asset URLs but restrict fetching them.
    if (path && !signal.aborted && image.getAttribute("src") === url) {
      window.open(url, "_blank", "noopener,noreferrer");
    }
  }
}
