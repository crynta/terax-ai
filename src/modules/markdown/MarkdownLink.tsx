import { isExternalUrl, openExternalUrl } from "@/lib/external-link";
import { cn } from "@/lib/utils";
import type { ComponentProps, MouseEventHandler } from "react";

export type MarkdownLinkProps = ComponentProps<"a"> & {
  node?: unknown;
  onSettled?: () => void;
  /** Opens a file a relative link points to (`data-local-path`, set by `rehypeLocalLinks`). */
  onOpenLocal?: (path: string) => void;
  "data-local-path"?: string;
};

export function MarkdownLink({
  children,
  href,
  node: _node,
  onClick,
  onSettled,
  onOpenLocal,
  "data-local-path": localPath,
  ...props
}: MarkdownLinkProps) {
  if (localPath) {
    // A button, not a link: the webview's own "Open Link" would navigate the app away.
    return (
      <button
        type="button"
        onClick={() => onOpenLocal?.(localPath)}
        title={localPath}
        className={cn(props.className, "inline cursor-pointer p-0 text-left")}
      >
        {children}
      </button>
    );
  }

  const handleClick: MouseEventHandler<HTMLAnchorElement> = (event) => {
    onClick?.(event);
    if (event.defaultPrevented || !href || !isExternalUrl(href)) return;

    event.preventDefault();
    void openExternalUrl(href, onSettled);
  };

  return (
    <a
      {...props}
      href={href}
      onClick={handleClick}
      rel="noreferrer"
      target="_blank"
    >
      {children}
    </a>
  );
}
