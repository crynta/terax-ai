import { drivePathKey } from "@/core/desktopPaths";

export function pathToFileUri(path: string): string {
  let p = path.startsWith("/") ? path : path.replaceAll("\\", "/");
  if (!p.startsWith("/")) p = `/${p}`;
  return `file://${p
    .split("/")
    .map((seg) =>
      encodeURIComponent(seg).replace(/%3A/g, ":").replace(/%2B/g, "+"),
    )
    .join("/")}`;
}

export function fileUriToPath(uri: string): string | null {
  if (!/^file:\//i.test(uri)) return null;
  let p: string;
  try {
    // URL treats localhost as local and keeps escaped # and ? in the path.
    const file = new URL(uri);
    if (file.hostname) return null;
    p = decodeURIComponent(file.pathname);
  } catch {
    return null;
  }
  // Windows drive-letter URIs carry a leading slash: file:///C:/dir
  if (/^\/[A-Za-z]:\//.test(p)) p = p.slice(1);
  return drivePathKey(p) ?? p;
}
