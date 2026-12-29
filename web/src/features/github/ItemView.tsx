import type { MergeMethod } from "@/core/commands";
import { openExternalUrl } from "@/core/external-link";
import { writeClipboardText } from "@/core/textClipboard";
import { openReview } from "@/features/review/open";
import type { ReviewTarget } from "@/features/review/open";
import { type ListHandle, ReviewList } from "@/features/review/ReviewList";
import { Count } from "@/features/review/ReviewRows";
import { kinds, linesOf } from "@/features/review/lib/files";
import { Button } from "@/ui/button";
import { Icon } from "@/ui/Icon";
import { MenuItem, MenuLabel, MenuSeparator } from "@/ui/menu-items";
import { DropdownMenu } from "@/ui/menu-popup";
import { Spinner } from "@/ui/spinner";
import { toast } from "@/ui/toast";
import {
  ArrowLeft01Icon,
  ArrowUpRight01Icon,
  Cancel01Icon,
  Copy01Icon,
  Folder01Icon,
  GithubIcon,
  MoreHorizontalIcon,
  Refresh01Icon,
  UnfoldLessIcon,
  UnfoldMoreIcon,
} from "@hugeicons/core-free-icons";
import {
  createMemo,
  createSignal,
  For,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import { createFolds } from "./createFolds";
import { createItem } from "./createItem";
import { itemDoor } from "./door";
import { ItemHead } from "./ItemHead";
import { StateIcon } from "./icons";
import { addressOf, type ItemRef, nameOf } from "./lib/links";
import { ago, canMerge, problemText, stateName } from "./lib/words";
import { MergeDialog } from "./MergeDialog";
import { Text } from "./Text";
import "./github.css";

const GET_GH = "https://cli.github.com";
const NOTHING: ReadonlySet<string> = new Set();
const never = () => false;
const nothing = () => {};

const plural = (count: number, one: string) =>
  `${count.toLocaleString("en")} ${one}${count === 1 ? "" : "s"}`;

/** One pull request or issue, in the place of the changes of a folder. */
export default function ItemView(props: {
  item: ItemRef;
  target: ReviewTarget;
  narrow: boolean;
  shortcut: string;
  onLeave(): void;
  onClose(): void;
}) {
  const ref = untrack(() => props.item);
  const { repo, number } = ref;
  const { item, files, problem, reading, refresh, merge } = createItem(ref);
  const pull = () => item()?.pull;
  const items = itemDoor(() => props.target.folder);
  const folds = createFolds({
    name: nameOf(repo),
    files: () => files()?.files ?? [],
  });
  /** The commit in question while the dialog is open. */
  const [merging, setMerging] = createSignal<string>();
  /** The files on screen are those of the newest commit. */
  const current = () => files()?.head === pull()?.headSha;
  let list: ListHandle | undefined;
  let body!: HTMLDivElement;

  const address = () => item()?.url ?? addressOf(ref);
  const browse = () => void openExternalUrl(address());
  const patches = createMemo(
    () => new Map((files()?.patches ?? []).map((p) => [p.path, p])),
  );
  const view = createMemo(() => ({
    key: files()?.of ?? "",
    spacing: true,
    patches: patches(),
    page: { root: repo.name },
  }));
  const done = () => folds.files().filter(folds.seen).length;

  onSettled(() => {
    if (props.target.focus) body.focus({ preventScroll: true });
  });

  async function mergeNow(method: MergeMethod, head: string) {
    const now = await merge(method, head);
    if (now?.state === "merged") toast(`Merged #${number}`);
    else if (now?.pull?.mergeable === "queued")
      toast(`#${number} waits in the merge queue`);
    else toast(`GitHub has not merged #${number} yet`);
  }

  function onKeyDown(event: KeyboardEvent) {
    if (
      event.defaultPrevented ||
      event.metaKey ||
      event.ctrlKey ||
      event.altKey
    )
      return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (props.narrow) props.onClose();
      props.onLeave();
      return;
    }
    if (event.key === "Enter" && (event.target as Element).closest("button, a"))
      return;
    if (list?.key(event.key)) event.preventDefault();
  }

  const Problem = () => (
    <Show when={problem()}>
      {(problem) => {
        const text = () => problemText(problem(), number);
        return (
          <div class="rv-state">
            <strong>{text().title}</strong>
            <Show when={text().text}>
              <p>{text().text}</p>
            </Show>
            <div class="gh-fix">
              <Show when={text().fix === "getGh"}>
                <Button
                  size="xs"
                  variant="secondary"
                  onClick={() => void openExternalUrl(GET_GH)}
                >
                  Get gh
                </Button>
              </Show>
              <Show when={text().fix === "signIn"}>
                <Button
                  size="xs"
                  variant="secondary"
                  onClick={() => {
                    const command = `gh auth login --hostname ${repo.host}`;
                    void writeClipboardText(command).then(() =>
                      toast("Copied", { description: command }),
                    );
                  }}
                >
                  Copy sign-in command
                </Button>
              </Show>
              <Show when={text().fix === "retry"}>
                <Button
                  size="xs"
                  variant="secondary"
                  onClick={() => void refresh()}
                >
                  Try again
                </Button>
              </Show>
              <Button size="xs" variant="ghost" onClick={browse}>
                Open on GitHub
              </Button>
            </div>
          </div>
        );
      }}
    </Show>
  );

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: The keys belong to everything inside the card.
    <div
      ref={body}
      class="rv-body"
      tabindex={-1}
      onKeyDown={(event) => onKeyDown(event)}
    >
      <header class="rv-head">
        <Show when={props.target.folder}>
          {(folder) => (
            <Button
              size="icon-xs"
              variant="ghost"
              aria-label="Back to the changes here"
              title="Back to the changes here"
              onClick={() => openReview({ folder: folder() })}
            >
              <Icon icon={ArrowLeft01Icon} strokeWidth={1.75} />
            </Button>
          )}
        </Show>
        <span class="gh-name">
          <Show when={item()}>
            {(item) => (
              <>
                <StateIcon state={item().state} pull={!!item().pull} />
                <b data-state={item().state}>{stateName[item().state]}</b>
              </>
            )}
          </Show>
          <span>#{number}</span>
          <Show when={reading()}>
            <Spinner class="rv-late size-3 text-muted-foreground" />
          </Show>
        </span>
        <Show when={folds.files().length}>
          <Button
            size="icon-xs"
            variant="ghost"
            aria-label={folds.anyOpen() ? "Collapse all" : "Expand all"}
            title={folds.anyOpen() ? "Collapse all" : "Expand all"}
            onClick={() =>
              folds.foldAll({ files: folds.anyOpen(), folders: false })
            }
          >
            <Icon
              icon={folds.anyOpen() ? UnfoldLessIcon : UnfoldMoreIcon}
              strokeWidth={1.75}
            />
          </Button>
        </Show>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label="Open on GitHub"
          title="Open on GitHub"
          onClick={browse}
        >
          <Icon icon={GithubIcon} strokeWidth={1.75} />
        </Button>
        <DropdownMenu
          label={`Actions for #${number}`}
          align="end"
          class="w-56"
          trigger={(trigger) => (
            <Button
              id={trigger.triggerId}
              size="icon-xs"
              variant="ghost"
              aria-label="More"
              title="More"
              aria-haspopup="menu"
              aria-expanded={trigger.open() ? "true" : "false"}
              aria-controls={trigger.open() ? trigger.id : undefined}
              onClick={trigger.toggle}
              onKeyDown={trigger.onKeyDown}
            >
              <Icon icon={MoreHorizontalIcon} strokeWidth={1.75} />
            </Button>
          )}
        >
          {() => (
            <>
              <MenuItem
                onSelect={() =>
                  void writeClipboardText(address()).then(() =>
                    toast("Link copied"),
                  )
                }
              >
                <Icon icon={Copy01Icon} strokeWidth={1.75} />
                Copy link
              </MenuItem>
              <Show when={folds.files().length}>
                <MenuItem
                  onSelect={() => folds.foldAll({ files: true, folders: true })}
                >
                  <Icon icon={Folder01Icon} strokeWidth={1.75} />
                  Collapse to folders
                </MenuItem>
              </Show>
              <MenuItem onSelect={() => void refresh()}>
                <Icon icon={Refresh01Icon} strokeWidth={1.75} />
                Refresh
              </MenuItem>
              <Show when={pull()}>
                <MenuSeparator />
                <MenuLabel class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 py-2">
                  <Keys keys="j k" does="Next, previous change" />
                  <Keys keys="[ ]" does="Previous, next file" />
                  <Keys keys="v" does="Viewed" />
                  <Keys keys="Esc" does="Back to the terminal" />
                </MenuLabel>
              </Show>
            </>
          )}
        </DropdownMenu>
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label="Close"
          title={`Close (${props.shortcut})`}
          onClick={() => {
            props.onClose();
            props.onLeave();
          }}
        >
          <Icon icon={Cancel01Icon} strokeWidth={1.75} />
        </Button>
      </header>
      <Show
        when={item()}
        fallback={
          <Show
            when={problem()}
            fallback={
              <div class="rv-state">
                <Spinner class="rv-late size-4 text-muted-foreground" />
              </div>
            }
          >
            <Problem />
          </Show>
        }
      >
        {(item) => (
          <Show
            when={pull()}
            fallback={
              <div class="gh-issue">
                <ItemHead item={item()} items={items} />
                <Show when={item().earlier}>
                  <button type="button" class="gh-earlier" onClick={browse}>
                    {plural(item().earlier, "earlier comment")} on GitHub
                    <Icon
                      icon={ArrowUpRight01Icon}
                      size={12}
                      strokeWidth={1.75}
                    />
                  </button>
                </Show>
                <For each={item().comments}>
                  {(comment) => (
                    <article class="gh-comment">
                      <p class="gh-by">
                        <b>{comment.author}</b>
                        {ago(comment.at)}
                      </p>
                      <Text body={comment.body} items={items} />
                    </article>
                  )}
                </For>
              </div>
            }
          >
            {(pull) => (
              <>
                <ItemHead item={item()} items={items} />
                <Show when={folds.parts().length > 1}>
                  <fieldset
                    class="rv-parts fade-x"
                    aria-label="What it changes"
                  >
                    <For each={folds.parts()} keyed={(part) => part.kind}>
                      {(part) => (
                        <button
                          type="button"
                          aria-pressed={
                            folds.kind() === part().kind ? "true" : "false"
                          }
                          onClick={() => folds.choose(part().kind)}
                        >
                          {kinds[part().kind]}
                          <Show
                            when={part().added + part().removed}
                            fallback={
                              <span class="rv-why">{part().files}</span>
                            }
                          >
                            <Count
                              added={part().added}
                              removed={part().removed}
                            />
                          </Show>
                        </button>
                      )}
                    </For>
                  </fieldset>
                </Show>
                <Show when={problem()}>
                  <Show when={files()} fallback={<Problem />}>
                    <div class="rv-notes">
                      This could not be brought up to date.
                    </div>
                  </Show>
                </Show>
                <Show when={files()?.truncated}>
                  <div class="rv-notes">
                    The first {files()?.files.length.toLocaleString("en")} of{" "}
                    {plural(pull().files, "file")}.
                  </div>
                </Show>
                <Show when={files() || !problem()}>
                  <div class="rv-main">
                    <Show
                      when={files()}
                      fallback={
                        <div class="rv-state">
                          <Spinner class="rv-late size-4 text-muted-foreground" />
                        </div>
                      }
                    >
                      <Show
                        when={folds.files().length}
                        fallback={
                          <div class="rv-state">
                            <strong>No files changed</strong>
                          </div>
                        }
                      >
                        <ReviewList
                          reading
                          view={view()}
                          folders={folds.folders()}
                          folded={folds.folded}
                          patch={(file) => patches().get(file.path)}
                          ended={() => true}
                          fresh={NOTHING}
                          comments={[]}
                          viewed={folds.seen}
                          closed={folds.closed}
                          canUndo={never}
                          handle={(handle) => {
                            list = handle;
                            if (document.activeElement === body) handle.focus();
                          }}
                          onTouch={nothing}
                          onLeave={nothing}
                          onFold={folds.fold}
                          onFoldFolder={folds.foldFolder}
                          onUnfold={nothing}
                          onViewed={folds.view}
                          onOpen={nothing}
                          onUndo={nothing}
                          onComment={nothing}
                          onEditComment={nothing}
                        />
                      </Show>
                    </Show>
                  </div>
                </Show>
                <footer class="rv-foot">
                  <span>
                    {done()
                      ? `${done()} of ${folds.files().length} viewed`
                      : plural(
                          folds.kind() ? folds.files().length : pull().files,
                          "file",
                        )}
                    <Count
                      {...(folds.kind() ? linesOf(folds.files()) : pull())}
                    />
                  </span>
                  <Show when={canMerge(pull()) && current()}>
                    <Button
                      size="xs"
                      variant="secondary"
                      onClick={() => setMerging(pull().headSha)}
                    >
                      Merge…
                    </Button>
                  </Show>
                </footer>
                <Show when={merging()}>
                  {(head) => (
                    <MergeDialog
                      number={number}
                      title={item().title}
                      base={pull().base}
                      methods={pull().methods}
                      merge={(method) => mergeNow(method, head())}
                      onDismiss={() => setMerging(undefined)}
                    />
                  )}
                </Show>
              </>
            )}
          </Show>
        )}
      </Show>
    </div>
  );
}

const Keys = (props: { keys: string; does: string }) => (
  <>
    <kbd class="font-mono text-foreground">{props.keys}</kbd>
    <span class="font-normal">{props.does}</span>
  </>
);
