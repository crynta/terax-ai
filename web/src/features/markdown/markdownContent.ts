import { isExternalUrl } from "@/core/external-link";
import { checkReadable } from "@/core/pathReadPolicy";
import {
  type HastNode,
  isAllowedLocalImage,
  resolveRelativeAsset,
} from "@/features/markdown/lib/assetPath";
import { rehypeHeadingAnchors } from "@/features/markdown/lib/headingAnchors";
import { gfmFromMarkdown } from "mdast-util-gfm";
import { gfm } from "micromark-extension-gfm";
import rehypeRaw from "rehype-raw";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";
import remarkParse from "remark-parse";
import remarkRehype from "remark-rehype";
import { unified } from "unified";

const processor = unified()
  .use(remarkParse)
  // The preview reads GFM. Register only the parser to avoid shipping its serializer.
  .data("micromarkExtensions", [gfm()])
  .data("fromMarkdownExtensions", [gfmFromMarkdown()])
  .use(remarkRehype, { allowDangerousHtml: true })
  .use(rehypeRaw)
  .use(rehypeSanitize, {
    ...defaultSchema,
    clobberPrefix: "",
    protocols: {
      ...defaultSchema.protocols,
      src: ["http", "https", "data"],
      href: ["http", "https", "mailto", "tel"],
    },
  })
  .use(rehypeHeadingAnchors)
  .freeze();

export function parseMarkdown(content: string): HastNode {
  return processor.runSync(processor.parse(content));
}

const assetOrigin = /^(?:asset:|(?:https?:)?\/\/asset\.localhost(?:[/:?#]|$))/i;
const imageData =
  /^data:image\/(?:avif|bmp|gif|jpeg|png|svg\+xml|webp|x-icon|vnd\.microsoft\.icon)[;,]/i;

function webUrl(value: string): string | undefined {
  // Backslashes are treated as separators by the web URL parser.
  const normalized = value.replace(/\\/g, "/");
  if (normalized.startsWith("//")) {
    try {
      return new URL(`https:${normalized}`).href;
    } catch {
      return undefined;
    }
  }
  return /^https?:\/\//i.test(value) ? value : undefined;
}

export function classifyImage(path: string, boundary: string, source: string) {
  const src = source.trim();
  if (assetOrigin.test(src)) return null;
  if (imageData.test(src)) return { kind: "inline", url: src } as const;
  const remote = webUrl(src);
  if (remote) return { kind: "remote", url: remote } as const;
  const absolute = resolveRelativeAsset(path, src);
  if (
    absolute &&
    isAllowedLocalImage(absolute, {
      boundary,
      isReadable: (file) => checkReadable(file).ok,
    })
  ) {
    return { kind: "local", path: absolute } as const;
  }
  return null;
}

export function classifyLink(path: string, source: string) {
  const href = source.trim();
  if (!href || assetOrigin.test(href)) return null;
  const external = webUrl(href);
  if (external || isExternalUrl(href)) {
    return { kind: "external", href: external ?? href } as const;
  }
  const hash = href.indexOf("#");
  const fragment = hash >= 0 ? href.slice(hash + 1) || undefined : undefined;
  const target =
    hash === 0 ? (fragment ? path : null) : resolveRelativeAsset(path, href);
  if (!target) return null;
  const relativeHref = /^(?:#|\.\.?\/)/.test(href) ? href : `./${href}`;
  return { kind: "local", href: relativeHref, path: target, fragment } as const;
}
