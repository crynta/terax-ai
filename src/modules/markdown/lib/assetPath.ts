// Pure helpers for pointing a markdown file's relative images at disk.

const WINDOWS_DRIVE = /^[a-zA-Z]:[\\/]/;
const URL_SCHEME = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;

/**
 * Absolute path of `src` as the markdown file at `base` would resolve it, or
 * null when `src` is not a plain relative reference (remote, data:, anchor,
 * root-relative or empty). Query and fragment are dropped and percent escapes
 * decoded, as a browser would before asking the file system.
 */
export function resolveRelativeAsset(base: string, src: string): string | null {
  const bare = src.trim().split(/[?#]/)[0];
  if (!bare || bare.startsWith("/") || bare.startsWith("\\")) return null;
  if (WINDOWS_DRIVE.test(bare)) return null;
  if (URL_SCHEME.test(bare)) return null;

  let decoded = bare;
  try {
    decoded = decodeURIComponent(bare);
  } catch {
    /* keep the raw text */
  }

  const backslashes = base.includes("\\") && !base.includes("/");
  const dirEnd = Math.max(base.lastIndexOf("/"), base.lastIndexOf("\\"));
  if (dirEnd < 0) return null;
  const [root, ...stack] = base.slice(0, dirEnd).replace(/\\/g, "/").split("/");

  for (const part of decoded.replace(/\\/g, "/").split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") stack.pop();
    else stack.push(part);
  }
  const joined = [root, ...stack].join("/");
  return backslashes ? joined.replace(/\//g, "\\") : joined;
}

const LOCAL_IMAGE_EXTENSIONS: ReadonlySet<string> = new Set([
  "png",
  "jpg",
  "jpeg",
  "gif",
  "webp",
  "avif",
  "svg",
  "bmp",
  "ico",
]);

const ASSET_URL = /^(?:asset:|(?:https?:)?\/\/asset\.localhost)/i;

function toPosix(path: string): string {
  return path.replace(/\\/g, "/");
}

function dirOf(path: string): string {
  const posix = toPosix(path);
  const i = posix.lastIndexOf("/");
  return i <= 0 ? posix.slice(0, i + 1) : posix.slice(0, i);
}

/** Lexical containment; `abs` must already be normalized (no `..`). */
export function isInsideRoot(root: string, abs: string): boolean {
  let r = toPosix(root).replace(/\/+$/, "");
  let a = toPosix(abs);
  if (/^[a-zA-Z]:/.test(r)) {
    r = r.toLowerCase();
    a = a.toLowerCase();
  }
  return a.startsWith(`${r}/`);
}

/**
 * The tree a preview may load images from: the workspace root when the
 * document lives in it, otherwise the document's own folder.
 */
export function previewBoundary(
  docPath: string,
  workspaceRoot: string | null,
): string {
  return workspaceRoot && isInsideRoot(workspaceRoot, docPath)
    ? workspaceRoot
    : dirOf(docPath);
}

export type LocalImagePolicy = {
  boundary: string;
  /** False for secret paths; the AI tools' read guard in production. */
  isReadable: (absolutePath: string) => boolean;
};

/**
 * The asset protocol is scoped to the whole disk, so a preview may only turn a
 * path into an asset URL when it stays under `boundary`, is an image type and
 * is not a secret path. Symlinks are not resolved here.
 */
export function isAllowedLocalImage(
  abs: string,
  policy: LocalImagePolicy,
): boolean {
  const name = toPosix(abs).split("/").pop() ?? "";
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
  return (
    LOCAL_IMAGE_EXTENSIONS.has(ext) &&
    isInsideRoot(policy.boundary, abs) &&
    policy.isReadable(abs)
  );
}

type HastNode = {
  type?: string;
  tagName?: string;
  properties?: Record<string, unknown>;
  children?: HastNode[];
};

type LocalImageOptions = {
  /**
   * Streamdown caches one processor per plugin list, keyed by plugin names and
   * JSON options. Functions drop out of that key, so this string names the
   * document and its asset grant and keeps two previews from sharing one.
   */
  cacheKey: string;
  basePath: string;
  toUrl: (absolutePath: string) => string;
  policy: LocalImagePolicy;
};

function localImages({ basePath, toUrl, policy }: LocalImageOptions) {
  const rewrite = (node: HastNode): void => {
    if (node.type === "element" && node.tagName === "img") {
      const src = node.properties?.src;
      if (typeof src === "string" && node.properties) {
        const abs = resolveRelativeAsset(basePath, src);
        if (abs) {
          if (isAllowedLocalImage(abs, policy)) {
            node.properties.src = toUrl(abs);
          }
        } else if (ASSET_URL.test(src.trim())) {
          delete node.properties.src;
        }
      }
    }
    node.children?.forEach(rewrite);
  };
  return (tree: unknown) => rewrite(tree as HastNode);
}

/**
 * Rehype plugin (a `[plugin, options]` pair) that rewrites relative `<img src>`
 * to `toUrl(absolutePath)` when `policy` allows it. A relative path it refuses
 * stays as written (it will not load), and a document-supplied asset-protocol
 * URL is dropped outright. It has to run after sanitize (which strips the asset
 * scheme) and before harden (which would block a relative URL it cannot
 * resolve). `grant` names the asset grant `toUrl` uses, so a new grant builds a
 * new processor instead of reusing one that still holds the old `toUrl`.
 */
export function rehypeLocalImages(
  basePath: string,
  toUrl: (absolutePath: string) => string,
  policy: LocalImagePolicy,
  grant = "",
): [typeof localImages, LocalImageOptions] {
  return [
    localImages,
    {
      cacheKey: `${basePath}\u0000${policy.boundary}\u0000${grant}`,
      basePath,
      toUrl,
      policy,
    },
  ];
}

type LocalLinkOptions = {
  basePath: string;
  boundary: string;
  isReadable: (absolutePath: string) => boolean;
};

function localLinks({ basePath, boundary, isReadable }: LocalLinkOptions) {
  const rewrite = (node: HastNode): void => {
    if (node.type === "element" && node.tagName === "a") {
      const href = node.properties?.href;
      if (typeof href === "string" && node.properties) {
        const target = localLinkTarget(basePath, boundary, href);
        if (target && isReadable(target)) {
          node.properties.dataLocalPath = target;
          const bare = href.trim();
          node.properties.href =
            bare.startsWith("./") || bare.startsWith("../")
              ? bare
              : `./${bare}`;
        }
      }
    }
    node.children?.forEach(rewrite);
  };
  return (tree: unknown) => rewrite(tree as HastNode);
}

/**
 * The file a relative link in the document at `basePath` points to, when it is a
 * file under `boundary`. Folders (a trailing slash), anchors, absolute paths and
 * URLs give null.
 */
export function localLinkTarget(
  basePath: string,
  boundary: string,
  href: string,
): string | null {
  const bare = href.trim().split(/[?#]/)[0];
  if (!bare || bare.endsWith("/") || bare.endsWith("\\")) return null;
  const abs = resolveRelativeAsset(basePath, bare);
  return abs && isInsideRoot(boundary, abs) ? abs : null;
}

/**
 * Rehype plugin (a `[plugin, options]` pair) that marks relative links to files
 * under `boundary` with `data-local-path` so the preview opens them in Terax.
 * A secret path (`isReadable` false) is left as written, which harden blocks.
 * Their `href` becomes explicitly path-relative (`./docs/x.md`), which harden
 * lets through; it would block a bare `docs/x.md`. Runs before harden.
 */
export function rehypeLocalLinks(
  basePath: string,
  boundary: string,
  isReadable: (absolutePath: string) => boolean,
): [typeof localLinks, LocalLinkOptions] {
  return [localLinks, { basePath, boundary, isReadable }];
}
