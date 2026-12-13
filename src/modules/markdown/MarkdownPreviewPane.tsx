import { MarkdownCode } from "@/components/ai-elements/markdown-code";
import { checkReadable } from "@/modules/ai/lib/security";
import { cn } from "@/lib/utils";
import { useAssetGrant } from "@/lib/useAssetGrant";
import { memo, useCallback, useLayoutEffect, useMemo, useRef } from "react";
import { defaultRehypePlugins, Streamdown } from "streamdown";
import {
  previewBoundary,
  rehypeLocalImages,
  rehypeLocalLinks,
} from "./lib/assetPath";
import { MarkdownLink, type MarkdownLinkProps } from "./MarkdownLink";
import { MarkdownViewToggle } from "./MarkdownViewToggle";
import { useMarkdownDocument } from "./useMarkdownDocument";
import { envCaps, type WorkspaceEnv } from "@/modules/workspace";

type Props = {
  path: string;
  env: WorkspaceEnv;
  /** Images load only from beneath this folder (the document's own folder if it lies outside). */
  workspaceRoot?: string | null;
  visible: boolean;
  onSetView: (mode: "rendered" | "raw") => void;
  /** Opens a file a relative link in the document points to. */
  onOpenFile?: (path: string) => void;
};

export function MarkdownPreviewPane({
  path,
  env,
  workspaceRoot = null,
  visible,
  onSetView,
  onOpenFile,
}: Props) {
  const status = useMarkdownDocument(path, visible, env);
  const scrollRef = useRef<HTMLDivElement>(null);
  const scrollTopRef = useRef(0);
  const content = status.kind === "ready" ? status.content : null;

  // A retargeted preview starts at the top, not at the old document's offset.
  // biome-ignore lint/correctness/useExhaustiveDependencies: path is the trigger.
  useLayoutEffect(() => {
    scrollTopRef.current = 0;
    if (scrollRef.current) scrollRef.current.scrollTop = 0;
  }, [path]);

  const onScroll = useCallback(() => {
    scrollTopRef.current = scrollRef.current?.scrollTop ?? 0;
  }, []);

  // New text replaces blocks in place; put the view back where the reader was
  // in case the swap collapsed the document for a frame.
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (el && content !== null && el.scrollTop !== scrollTopRef.current) {
      el.scrollTop = scrollTopRef.current;
    }
  }, [content]);

  return (
    <div
      className={cn(
        "relative flex h-full w-full flex-col overflow-hidden bg-background",
        !visible && "pointer-events-none",
      )}
    >
      <MarkdownViewToggle mode="rendered" onChange={onSetView} />
      <div ref={scrollRef} onScroll={onScroll} className="flex-1 overflow-auto">
        <div className="px-8 py-6">
          {status.kind === "loading" && (
            <p className="text-[12px] text-muted-foreground">Loading…</p>
          )}
          {status.kind === "error" && (
            <p className="text-[12px] text-destructive">
              Failed to read file: {status.message}
            </p>
          )}
          {status.kind === "binary" && (
            <p className="text-[12px] text-muted-foreground">
              Binary file — cannot render as markdown.
            </p>
          )}
          {status.kind === "toolarge" && (
            <p className="text-[12px] text-muted-foreground">
              File is {status.size} bytes; limit {status.limit}.
            </p>
          )}
          {content !== null && (
            <MarkdownBody
              path={path}
              boundary={previewBoundary(path, workspaceRoot)}
              content={content}
              assets={envCaps(env).mediaPreview}
              onOpenFile={onOpenFile}
            />
          )}
        </div>
      </div>
    </div>
  );
}

/** A transparent pixel while the asset grant is pending, so nothing reads "blocked". */
const PENDING_IMAGE =
  "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

const MarkdownBody = memo(function MarkdownBody({
  path,
  boundary,
  content,
  assets,
  onOpenFile,
}: {
  path: string;
  boundary: string;
  content: string;
  onOpenFile?: (path: string) => void;
  /** Local images need a native asset grant, which remote workspaces lack. */
  assets: boolean;
}) {
  const {
    urlFor: assetUrlFor,
    error: assetError,
    retry,
  } = useAssetGrant(assets ? boundary : null);
  // The grant's URL for the boundary names the token, so the image plugin's
  // cache key changes when the grant arrives (see rehypeLocalImages).
  const pending = assets && !assetError;
  const grant = assetUrlFor(boundary) ?? (pending ? "pending" : "none");
  const rehypePlugins = useMemo(() => {
    const d = defaultRehypePlugins;
    return [
      d.raw,
      d.sanitize,
      rehypeLocalImages(
        path,
        // Without a grant coming, "data:," makes harden show the image as blocked.
        (abs) => assetUrlFor(abs) ?? (pending ? PENDING_IMAGE : "data:,"),
        { boundary, isReadable: (abs) => checkReadable(abs).ok },
        grant,
      ),
      rehypeLocalLinks(path, boundary, (abs) => checkReadable(abs).ok),
      d.harden,
    ];
  }, [path, boundary, assetUrlFor, grant, pending]);
  const openFileRef = useRef(onOpenFile);
  openFileRef.current = onOpenFile;
  const components = useMemo(
    () => ({
      a: (props: MarkdownLinkProps) => (
        <MarkdownLink
          {...props}
          onOpenLocal={(target) => openFileRef.current?.(target)}
        />
      ),
      code: MarkdownCode,
    }),
    [],
  );

  return (
    <>
      {assetError && (
        <div className="mb-3 text-xs text-muted-foreground">
          <p role="alert">Local images unavailable: {assetError}</p>
          <button type="button" className="underline" onClick={retry}>
            Retry images
          </button>
        </div>
      )}
      <Streamdown
        // Streamdown's memo ignores rehypePlugins, so a new asset grant would
        // never re-render the images; the key makes it.
        key={grant}
        className="select-text [&>*:first-child]:mt-0 [&>*:last-child]:mb-0"
        components={components}
        rehypePlugins={rehypePlugins}
        mode="static"
        parseIncompleteMarkdown={false}
      >
        {content}
      </Streamdown>
    </>
  );
});
