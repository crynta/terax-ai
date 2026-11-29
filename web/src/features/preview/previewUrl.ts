import { isAllowedPreviewUrl as allowedWebUrl } from "@shared/modules/preview/lib/previewUrl";

export function isAllowedPreviewUrl(raw: string): boolean {
  if (!allowedWebUrl(raw)) return false;
  // The Solid shell also registers a state-stream origin on WebView2.
  return new URL(raw).hostname.replace(/\.$/, "") !== "terax-state.localhost";
}
