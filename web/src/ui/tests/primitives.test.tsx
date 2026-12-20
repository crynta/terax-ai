import { Alert, AlertDescription } from "@/ui/alert";
import { Badge } from "@/ui/badge";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
} from "@/ui/breadcrumb";
import { Button } from "@/ui/button";
import {
  ButtonGroup,
  ButtonGroupSeparator,
  ButtonGroupText,
} from "@/ui/button-group";
import { Card, CardContent, CardHeader, CardTitle } from "@/ui/card";
import { Checkbox } from "@/ui/checkbox";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/ui/collapsible";
import { FileIcon, FolderIcon } from "@/ui/FileIcon";
import { Icon } from "@/ui/Icon";
import { Input } from "@/ui/input";
import { Kbd, KbdGroup } from "@/ui/kbd";
import { Label } from "@/ui/label";
import { Progress } from "@/ui/progress";
import { ScrollArea } from "@/ui/scroll-area";
import { Skeleton } from "@/ui/skeleton";
import { Spinner } from "@/ui/spinner";
import { Switch } from "@/ui/switch";
import { Textarea } from "@/ui/textarea";
import { ToggleGroup, ToggleGroupItem } from "@/ui/toggle-group";
import { Tick02Icon } from "@hugeicons/core-free-icons";
import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";

afterEach(cleanup);

it("exposes a native labeled checkbox, including its mixed state and form reset", async () => {
  const onChange = vi.fn();
  const { getByRole, getByText } = render(() => (
    <form aria-label="Changes">
      <Checkbox
        id="changes"
        name="changes"
        value="staged"
        defaultChecked="indeterminate"
        onCheckedChange={onChange}
      />
      <Label for="changes">Stage changes</Label>
    </form>
  ));
  const checkbox = getByRole<HTMLInputElement>("checkbox", {
    name: "Stage changes",
  });
  const form = getByRole<HTMLFormElement>("form");
  expect(checkbox.indeterminate).toBe(true);
  expect(checkbox.checked).toBe(false);

  fireEvent.click(getByText("Stage changes"));
  flush();
  expect(checkbox.indeterminate).toBe(false);
  expect(checkbox.checked).toBe(true);
  expect(onChange).toHaveBeenCalledWith(true);
  expect(new FormData(form).get("changes")).toBe("staged");

  form.reset();
  await Promise.resolve();
  flush();
  expect(checkbox.indeterminate).toBe(true);
  expect(checkbox.checked).toBe(false);
  expect(onChange).toHaveBeenCalledOnce();
});

it("resets a checkbox only for its current form, unless reset is canceled", async () => {
  const [owner, setOwner] = createSignal("first");
  const { getByRole } = render(() => (
    <>
      <form id="first" aria-label="First" />
      <form id="second" aria-label="Second" />
      <Checkbox form={owner()} aria-label="Include changes" />
    </>
  ));
  const first = getByRole<HTMLFormElement>("form", { name: "First" });
  const second = getByRole<HTMLFormElement>("form", { name: "Second" });
  const checkbox = getByRole<HTMLInputElement>("checkbox");
  checkbox.click();
  setOwner("second");
  flush();

  first.reset();
  await Promise.resolve();
  flush();
  expect(checkbox.checked).toBe(true);

  second.addEventListener("reset", (event) => event.preventDefault(), {
    once: true,
  });
  second.reset();
  await Promise.resolve();
  flush();
  expect(checkbox.checked).toBe(true);

  second.reset();
  await Promise.resolve();
  flush();
  expect(checkbox.checked).toBe(false);
  expect(checkbox.closest("[data-state]")?.getAttribute("data-state")).toBe(
    "unchecked",
  );
});

it("activates a breadcrumb button without submitting its form", () => {
  const goHome = vi.fn();
  const submit = vi.fn((event: SubmitEvent) => event.preventDefault());
  const { getByRole } = render(() => (
    <form onSubmit={submit}>
      <BreadcrumbLink as="button" onClick={goHome}>
        Home
      </BreadcrumbLink>
    </form>
  ));

  getByRole("button", { name: "Home" }).click();
  expect(goHome).toHaveBeenCalledOnce();
  expect(submit).not.toHaveBeenCalled();
});

it("keeps a controlled switch in sync with its value and native disabled state", () => {
  const [checked, setChecked] = createSignal(false);
  const [disabled, setDisabled] = createSignal(false);
  const onChange = vi.fn();
  const { getByRole } = render(() => (
    <Switch
      checked={checked()}
      disabled={disabled()}
      aria-label="Enable agents"
      onCheckedChange={onChange}
    />
  ));
  const control = getByRole<HTMLInputElement>("switch", {
    name: "Enable agents",
  });
  expect(control.getAttribute("aria-checked")).toBe("false");

  control.click();
  flush();
  expect(onChange).toHaveBeenCalledWith(true);
  expect(control.checked).toBe(false);
  expect(control.getAttribute("aria-checked")).toBe("false");

  setChecked(true);
  setDisabled(true);
  flush();
  expect(control.getAttribute("aria-checked")).toBe("true");
  expect(control.checked).toBe(true);
  expect(control.disabled).toBe(true);
  control.click();
  expect(onChange).toHaveBeenCalledOnce();
});

it("updates a collapsible trigger and hides its content when closed", () => {
  const { getByRole, queryByText } = render(() => (
    <Collapsible>
      <CollapsibleTrigger>Details</CollapsibleTrigger>
      <CollapsibleContent>Panel contents</CollapsibleContent>
    </Collapsible>
  ));
  const trigger = getByRole("button", { name: "Details" });
  expect(trigger.getAttribute("aria-expanded")).toBe("false");
  expect(queryByText("Panel contents")).toBeNull();

  trigger.click();
  flush();
  expect(trigger.getAttribute("aria-expanded")).toBe("true");
  expect(queryByText("Panel contents")?.id).toBe(
    trigger.getAttribute("aria-controls"),
  );

  trigger.click();
  flush();
  expect(trigger.getAttribute("aria-expanded")).toBe("false");
  expect(queryByText("Panel contents")).toBeNull();
});

it("moves focus and selection past disabled radios outside a toolbar", () => {
  const onChange = vi.fn();
  const { getByRole } = render(() => (
    <ToggleGroup
      aria-label="View"
      type="single"
      defaultValue="first"
      onValueChange={onChange}
    >
      <ToggleGroupItem value="first">First</ToggleGroupItem>
      <ToggleGroupItem value="disabled" disabled>
        Disabled
      </ToggleGroupItem>
      <ToggleGroupItem value="last">Last</ToggleGroupItem>
    </ToggleGroup>
  ));
  const first = getByRole("radio", { name: "First" });
  const last = getByRole("radio", { name: "Last" });
  expect(first.tabIndex).toBe(0);
  expect(last.tabIndex).toBe(-1);
  first.focus();
  fireEvent.keyDown(first, { key: "ArrowRight" });
  flush();
  expect(document.activeElement).toBe(last);
  expect(first.tabIndex).toBe(-1);
  expect(last.tabIndex).toBe(0);
  expect(last.getAttribute("aria-pressed")).toBeNull();
  expect(onChange).toHaveBeenCalledExactlyOnceWith("last");
  expect(last.getAttribute("aria-checked")).toBe("true");
  expect(first.getAttribute("aria-checked")).toBe("false");
});

it.each(["toolbar", "multiple"] as const)(
  "keeps %s toggle navigation focus-only",
  (kind) => {
    const onChange = vi.fn();
    const { getByText } = render(() => (
      <div role={kind === "toolbar" ? "toolbar" : undefined}>
        <ToggleGroup
          {...(kind === "toolbar"
            ? { type: "single" as const, defaultValue: "first" }
            : { type: "multiple" as const, defaultValue: ["first"] })}
          onValueChange={onChange}
        >
          <ToggleGroupItem value="first">First</ToggleGroupItem>
          <ToggleGroupItem value="last">Last</ToggleGroupItem>
        </ToggleGroup>
      </div>
    ));
    const first = getByText("First");
    const last = getByText("Last");
    first.focus();
    fireEvent.keyDown(first, { key: "ArrowRight" });
    flush();
    expect(document.activeElement).toBe(last);
    expect(onChange).not.toHaveBeenCalled();
    expect(first.dataset.state).toBe("on");
    expect(last.dataset.state).toBe("off");
  },
);

it("preserves Hugeicons geometry and uses SVG attributes for absolute stroke width", () => {
  const { container } = render(() => (
    <Icon icon={Tick02Icon} size={12} strokeWidth={2} absoluteStrokeWidth />
  ));
  const svg = container.querySelector("svg");
  const path = svg?.querySelector("path");
  expect(svg?.getAttribute("viewBox")).toBe("0 0 24 24");
  expect(svg?.getAttribute("width")).toBe("12");
  expect(path?.namespaceURI).toBe("http://www.w3.org/2000/svg");
  expect(path?.getAttribute("stroke-width")).toBe("4");
  expect(path?.getAttribute("stroke-linecap")).toBe("round");
});

it("reuses the lazy Catppuccin resolver for file name and expanded folder icons", async () => {
  const [expanded, setExpanded] = createSignal(false);
  const { container } = render(() => (
    <>
      <FileIcon name="Dockerfile" width={16} height={16} />
      <FolderIcon name="src" expanded={expanded()} width={16} height={16} />
    </>
  ));
  expect(container.querySelector("span")?.style.width).toBe("16px");
  await waitFor(() =>
    expect(container.querySelectorAll("img")).toHaveLength(2),
  );
  const [file, folder] = Array.from(container.querySelectorAll("img"));
  expect(file.src).toMatch(/\/assets\/file-icons-[a-f0-9]+\/.+\.svg$/);
  const closed = folder.src;
  setExpanded(true);
  flush();
  expect(container.querySelectorAll("img")[1].src).not.toBe(closed);
});

it("renders the stateless primitives with native attributes, slots and class overrides", () => {
  const [outline, setOutline] = createSignal(false);
  const goHome = vi.fn();
  const { getByRole, getByText, container } = render(() => (
    <Card size="sm" class="rounded-md">
      <CardHeader>
        <CardTitle>Workspace</CardTitle>
      </CardHeader>
      <CardContent>
        <Breadcrumb>
          <BreadcrumbList>
            <BreadcrumbItem>
              <BreadcrumbLink as="button" type="button" onClick={goHome}>
                Home
              </BreadcrumbLink>
            </BreadcrumbItem>
          </BreadcrumbList>
        </Breadcrumb>
        <ButtonGroup aria-label="Actions">
          <Button
            variant={outline() ? "outline" : "ghost"}
            size="xs"
            class="h-10"
          >
            Apply
          </Button>
          <ButtonGroupSeparator />
          <ButtonGroupText>Unsaved</ButtonGroupText>
        </ButtonGroup>
        <Badge as="a" href="/workspace" variant="outline">
          Details
        </Badge>
        <Input aria-label="Name" name="name" type="search" value="Terax" />
        <Textarea aria-label="Notes" rows={3} placeholder="Add a note" />
        <Progress aria-label="Progress" value={2} max={4} />
        <ScrollArea viewportProps={{ "aria-label": "Files" }}>
          <Alert>
            <AlertDescription>No files found</AlertDescription>
          </Alert>
        </ScrollArea>
        <KbdGroup>
          <Kbd>Esc</Kbd>
        </KbdGroup>
        <Skeleton aria-hidden="true" />
        <Spinner />
      </CardContent>
    </Card>
  ));

  expect(getByText("Workspace").dataset.slot).toBe("card-title");
  expect(container.firstElementChild?.getAttribute("data-size")).toBe("sm");
  expect(container.firstElementChild?.classList.contains("rounded-4xl")).toBe(
    false,
  );
  expect(getByRole("navigation", { name: "breadcrumb" })).toBeDefined();
  const home = getByRole("button", { name: "Home" });
  expect(home.getAttribute("type")).toBe("button");
  home.click();
  expect(goHome).toHaveBeenCalledOnce();
  const apply = getByRole("button", { name: "Apply" });
  expect(apply.dataset.variant).toBe("ghost");
  expect(apply.dataset.size).toBe("xs");
  expect(apply.classList.contains("h-10")).toBe(true);
  expect(apply.classList.contains("h-6")).toBe(false);
  setOutline(true);
  flush();
  expect(apply.dataset.variant).toBe("outline");
  expect(getByText("Unsaved").classList.contains("bg-muted")).toBe(true);
  expect(
    container
      .querySelector("[data-slot='button-group-separator']")
      ?.getAttribute("data-orientation"),
  ).toBe("vertical");
  expect(getByRole("link", { name: "Details" }).getAttribute("href")).toBe(
    "/workspace",
  );
  expect(getByRole<HTMLInputElement>("searchbox", { name: "Name" }).value).toBe(
    "Terax",
  );
  expect(getByRole("textbox", { name: "Notes" }).getAttribute("rows")).toBe(
    "3",
  );
  expect(
    getByRole("progressbar", { name: "Progress" }).getAttribute(
      "aria-valuetext",
    ),
  ).toBe("50%");
  expect(
    getByRole("alert")
      .closest("[data-slot='scroll-area-viewport']")
      ?.getAttribute("aria-label"),
  ).toBe("Files");
  expect(getByText("Esc").parentElement?.dataset.slot).toBe("kbd-group");
  expect(
    container
      .querySelector("[data-slot='skeleton']")
      ?.classList.contains("animate-pulse"),
  ).toBe(true);
  expect(
    getByRole("status", { name: "Loading" }).classList.contains("animate-spin"),
  ).toBe(true);
});
