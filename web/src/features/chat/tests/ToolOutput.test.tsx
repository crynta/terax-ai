import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { ChatMarkdown } from "../ChatMarkdown";
import { ToolOutput } from "../ToolOutput";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

it("shows bash streams, exit status, timeout, truncation and the resulting cwd", () => {
  const view = render(() => (
    <ToolOutput
      name="bash_run"
      output={{
        stdout: "normal output",
        stderr: "diagnostics",
        exit_code: 3,
        timed_out: true,
        truncated: true,
        cwd_after: "/workspace",
      }}
    />
  ));
  expect(view.getByText("normal output")).toBeDefined();
  expect(view.getByText("exit 3")).toBeDefined();
  expect(view.getByText("timed out")).toBeDefined();
  expect(view.getByText("truncated")).toBeDefined();
  expect(view.getByText("cwd → /workspace")).toBeDefined();
  fireEvent.click(view.getByRole("button", { name: /stderr/ }));
  flush();
  expect(view.getByText("diagnostics")).toBeDefined();
  expect(view.queryByText("normal output")).toBeNull();
});

it("renders native grep, glob and directory results and unknown tool JSON", () => {
  const view = render(() => (
    <>
      <ToolOutput
        name="grep"
        output={{
          hits: [{ rel: "grep.ts", line: 42, text: "hello" }],
          files_scanned: 2,
          pattern: "hello",
        }}
      />
      <ToolOutput
        name="glob"
        output={{
          hits: [{ path: "/workspace/src/glob.ts", rel: "src/glob.ts" }],
        }}
      />
      <ToolOutput
        name="list_directory"
        output={{
          entries: [
            { name: "child", kind: "dir" },
            { name: "file.ts", kind: "file" },
          ],
        }}
      />
      <ToolOutput name="custom_tool" output={{ result: "raw-result" }} />
    </>
  ));
  expect(view.getByText("grep.ts:42")).toBeDefined();
  expect(view.getByText("hello").tagName).toBe("MARK");
  expect(view.getByText("1 hit · 2 files scanned")).toBeDefined();
  expect(view.getByText("src/glob.ts")).toBeDefined();
  expect(view.getByText("child/")).toBeDefined();
  expect(view.getByText("file.ts")).toBeDefined();
  expect(view.getByText(/raw-result/).tagName).toBe("PRE");
});

it("inserts a suggestion only after a click and retries a refused insert", async () => {
  const insert = vi
    .fn<(command: string) => Promise<boolean>>()
    .mockResolvedValueOnce(false)
    .mockResolvedValueOnce(true);
  const view = render(() => (
    <ToolOutput
      name="suggest_command"
      output={{ command: "echo review me", explanation: "Print a message" }}
      insert={insert}
    />
  ));
  expect(view.getByText("Print a message")).toBeDefined();
  const button = view.getByRole("button", {
    name: "Insert into terminal",
  }) as HTMLButtonElement;
  expect(insert).not.toHaveBeenCalled();
  fireEvent.click(button);
  flush();
  expect(button.disabled).toBe(true);
  await waitFor(() => expect(button.disabled).toBe(false));
  fireEvent.click(button);
  await view.findByRole("button", { name: "Inserted" });
  expect(insert.mock.calls).toEqual([["echo review me"], ["echo review me"]]);
});

it("preserves literal code while only wrapping styled tokens", async () => {
  const code = "const item = list.map(x => x + 1);\n// <img src=x>";
  const view = render(() => (
    <ChatMarkdown text={`\x60\x60\x60ts\n${code}\n\x60\x60\x60`} />
  ));
  const fence = view.container.querySelector("code");
  await waitFor(() =>
    expect(fence?.querySelector(".tok-keyword")).toBeTruthy(),
  );
  expect(fence?.textContent).toBe(code);
  expect(
    fence?.querySelector("img, span:not([class]), span[class='']"),
  ).toBeNull();
});

it("shows copied feedback after copying fenced code", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  const clipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
  try {
    const view = render(() => (
      <ChatMarkdown text={"\x60\x60\x60text\noutput\n\x60\x60\x60"} />
    ));
    fireEvent.click(view.getByRole("button", { name: "Copy code" }));
    expect(writeText).toHaveBeenCalledWith("output");
    await view.findByRole("button", { name: "Copied" });
  } finally {
    if (clipboard) Object.defineProperty(navigator, "clipboard", clipboard);
    else Reflect.deleteProperty(navigator, "clipboard");
  }
});

it("starts on stderr for a timed command with no stdout", () => {
  const view = render(() => (
    <ToolOutput
      name="bash_run"
      output={{ stdout: "", stderr: "timed diagnostics", timed_out: true }}
    />
  ));
  expect(
    view.getByRole("button", { name: /stderr/ }).getAttribute("aria-pressed"),
  ).toBe("true");
  expect(view.getByText("timed diagnostics")).toBeDefined();
});

it("shows readable job and task results and renders failures before success text", () => {
  const view = render(() => (
    <>
      <ToolOutput
        name="bash_logs"
        output={{
          bytes: "job output",
          exited: true,
          dropped: 30,
          exit_code: 0,
        }}
      />
      <ToolOutput
        name="bash_list"
        output={{
          processes: [{ handle: 12, command: "echo working", exited: false }],
        }}
      />
      <ToolOutput
        name="todo_write"
        output={{ ok: true, count: 2, inProgress: "Check report" }}
      />
      <ToolOutput
        name="open_preview"
        output={{ error: "Preview unavailable", url: "http://localhost:3000" }}
      />
      <ToolOutput
        name="spawn_coding_agent"
        output={{ ok: false, message: "Agent unavailable" }}
      />
    </>
  ));
  expect(view.getByText("job output").tagName).toBe("PRE");
  expect(view.getByText("30 bytes dropped")).toBeDefined();
  expect(view.getByText("echo working")).toBeDefined();
  expect(view.getByText(/Task list updated/)).toBeDefined();
  expect(view.queryByText(/Preview opened/)).toBeNull();
  expect(view.getByText("Preview unavailable")).toBeDefined();
  expect(view.queryByText(/Agent started/)).toBeNull();
  expect(view.getByText("Agent unavailable")).toBeDefined();
});
