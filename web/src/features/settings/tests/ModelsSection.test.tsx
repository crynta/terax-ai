import { toast } from "@/ui/toast";
import type { Settings_Serialize } from "@/core/commands";
import { SettingsProvider } from "@/features/settings/form";
import { ModelsSection } from "@/features/settings/ModelsSection";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@solidjs/testing-library";
import { createSignal, flush } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const ipc = vi.hoisted(() => ({
  settingsKeyMasks: vi.fn(),
  secretsSet: vi.fn(),
  secretsDelete: vi.fn(),
  settingsUpdate: vi.fn(),
  settingsEditEndpoint: vi.fn(),
  lmPing: vi.fn(),
  useTopic: vi.fn(),
}));

vi.mock("@/core/commands", () => ({ commands: ipc }));
vi.mock("@/core/settingsBindings", () => ({ commands: ipc }));
vi.mock("@/ui/toast", () => ({ toast: { error: vi.fn() } }));
vi.mock("@/core/state", () => ({ useTopic: ipc.useTopic }));

const base = {
  defaultModelId: "gpt-5.4-mini",
  sttProvider: "groq",
  groqSttModel: "whisper-large-v3-turbo",
  whispercppBaseURL: "http://127.0.0.1:8080",
  autocompleteEnabled: false,
  autocompleteTrigger: "auto",
  autocompleteProvider: "cerebras",
  autocompleteModelId: "gpt-oss-120b",
  shortcuts: {},
  lmstudioModelId: "",
  mlxModelId: "",
  ollamaModelId: "",
  openrouterModelId: "",
  openaiCompatibleBaseURL: "",
  openaiCompatibleModelId: "",
  customEndpoints: [],
} satisfies Partial<Settings_Serialize>;

function setup(overrides?: Partial<Settings_Serialize>) {
  const [prefs, setPrefs] = createSignal<Partial<Settings_Serialize>>({
    ...base,
    ...overrides,
  });
  ipc.useTopic.mockReturnValue({
    get value() {
      return prefs();
    },
  });
  const ui = render(() => (
    <SettingsProvider>
      <ModelsSection />
    </SettingsProvider>
  ));
  return {
    ...ui,
    patch(fields: Partial<Settings_Serialize>) {
      setPrefs((previous) => ({ ...previous, ...fields }));
      flush();
    },
  };
}

function commit(input: HTMLElement, value: string) {
  fireEvent.input(input, { target: { value } });
  flush();
  fireEvent.blur(input);
}

beforeEach(() => {
  ipc.settingsKeyMasks.mockResolvedValue([]);
  ipc.secretsSet.mockResolvedValue(null);
  ipc.secretsDelete.mockResolvedValue(null);
  ipc.settingsUpdate.mockResolvedValue(null);
  ipc.settingsEditEndpoint.mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

it("loads speech from the snapshot and writes edits through typed settings commands", async () => {
  const ui = setup();
  const model = await ui.findByRole<HTMLInputElement>("textbox", {
    name: "Speech model",
  });
  expect(model.value).toBe("whisper-large-v3-turbo");
  commit(model, " whisper-large-v3 ");
  expect(ipc.settingsUpdate).toHaveBeenCalledWith(
    { groqSttModel: "whisper-large-v3" },
    null,
  );

  fireEvent.keyDown(ui.getByRole("button", { name: /Voice input/ }), {
    key: "Enter",
  });
  fireEvent.click(
    await screen.findByRole("option", { name: "Whisper.cpp (local)" }),
  );
  expect(ipc.settingsUpdate).toHaveBeenLastCalledWith(
    { sttProvider: "whispercpp" },
    null,
  );

  ui.patch({ sttProvider: "whispercpp" });
  const url = ui.getByRole<HTMLInputElement>("textbox", {
    name: "Whisper.cpp address",
  });
  expect(url.value).toBe("http://127.0.0.1:8080");
});

it("saves API key drafts exclusively to the keyring and keeps only a mask in the card", async () => {
  const ui = setup();
  fireEvent.click(await ui.findByRole("button", { name: "Add provider" }));
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: "OpenAI" }));
  flush();
  const input = ui.getByLabelText("API key");
  fireEvent.input(input, { target: { value: "sk-test-secret-example" } });
  flush();
  fireEvent.click(ui.getByRole("button", { name: "Save" }));

  await waitFor(() =>
    expect(ipc.secretsSet).toHaveBeenCalledWith(
      "terax-ai",
      "openai-api-key",
      "sk-test-secret-example",
    ),
  );
  await ui.findByText("Connected");
  expect(ui.getByText("sk-t••••••••mple")).toBeTruthy();
  expect(ui.queryByLabelText("API key")).toBeNull();
  expect(ipc.settingsUpdate).not.toHaveBeenCalled();
  expect(ipc.settingsEditEndpoint).not.toHaveBeenCalled();
});

it("rejects invalid context locally, reverts a rejected draft, and preserves the endpoint if deletion fails", async () => {
  ipc.settingsEditEndpoint.mockRejectedValueOnce({
    customEndpoints: "Context update failed",
  });
  ipc.secretsDelete.mockRejectedValueOnce(new Error("Keyring denied deletion"));
  const ui = setup({
    customEndpoints: [
      {
        id: "custom",
        name: "Custom",
        baseURL: "",
        modelId: "model",
        contextLimit: 128000,
      },
    ],
  });

  const context = await ui.findByRole<HTMLInputElement>("textbox", {
    name: "Context",
  });
  for (const invalid of ["500", "1000.5", "invalid"]) {
    commit(context, invalid);
    await waitFor(() => expect(context.value).toBe("128000"));
    expect(ipc.settingsEditEndpoint).not.toHaveBeenCalled();
  }
  commit(context, "160000");
  await waitFor(() => expect(context.value).toBe("128000"));
  expect(toast.error).toHaveBeenCalledWith(
    "customEndpoints: Context update failed",
  );
  expect(ipc.settingsEditEndpoint).toHaveBeenCalledWith(
    "custom",
    { kind: "contextLimit", value: 160000 },
    false,
  );

  fireEvent.click(ui.getByRole("button", { name: "Remove endpoint" }));
  await waitFor(() =>
    expect(toast.error).toHaveBeenCalledWith("Could not remove credential", {
      description: "Error: Keyring denied deletion",
    }),
  );
  expect(ipc.secretsDelete).toHaveBeenCalledWith(
    "terax-ai",
    "compat-custom-api-key",
  );
  expect(ipc.settingsEditEndpoint).toHaveBeenCalledTimes(1);
  expect(ui.getByRole("button", { name: /Custom/ })).toBeTruthy();
});

it("keeps a custom endpoint expanded after saving its URL and preserves an in-progress model ID", async () => {
  const endpoint = {
    id: "custom",
    name: "Custom",
    baseURL: "",
    modelId: "",
    contextLimit: 128000,
  };
  const ui = setup({ customEndpoints: [endpoint] });
  const url = await ui.findByRole("textbox", { name: "Base URL" });
  commit(url, "https://example.test/v1");
  const model = ui.getByRole<HTMLInputElement>("textbox", { name: "Model ID" });
  fireEvent.input(model, { target: { value: "my-draft" } });
  ui.patch({
    customEndpoints: [
      { ...endpoint, baseURL: "https://example.test/v1", modelId: "external" },
    ],
  });
  expect(ui.getByRole("textbox", { name: "Model ID" })).toBe(model);
  expect(model.value).toBe("my-draft");
  fireEvent.blur(model);
  expect(ipc.settingsEditEndpoint).toHaveBeenLastCalledWith(
    "custom",
    { kind: "modelId", value: "my-draft" },
    false,
  );
});

it("tests the current local URL draft and connects the local provider after a topic update", async () => {
  ipc.lmPing.mockResolvedValue(200);
  const ui = setup({ ollamaBaseURL: "http://localhost:11434/v1" });
  fireEvent.click(await ui.findByRole("button", { name: "Add provider" }));
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: "Ollama" }));
  flush();

  const url = ui.getByRole<HTMLInputElement>("textbox", { name: "Base URL" });
  expect(url.value).toBe("http://localhost:11434/v1");
  fireEvent.input(url, { target: { value: "http://localhost:9000/v1" } });
  flush();
  fireEvent.click(ui.getByRole("button", { name: "Test" }));
  expect(await ui.findByText("The server answered.")).toBeTruthy();
  expect(ipc.lmPing).toHaveBeenCalledWith("http://localhost:9000/v1");

  commit(ui.getByRole("textbox", { name: "Model ID" }), "qwen");
  expect(ipc.settingsUpdate).toHaveBeenCalledWith(
    { ollamaModelId: "qwen" },
    null,
  );
  ui.patch({ ollamaModelId: "qwen" });
  expect(ui.getByText("Connected")).toBeTruthy();
});

it("uses returned masks for connected models and applies chat and autocomplete selections", async () => {
  ipc.settingsKeyMasks.mockImplementation((_service, accounts: string[]) =>
    Promise.resolve(
      accounts.map((account) =>
        account === "openai-api-key" ? "sk-t••••••••mple" : null,
      ),
    ),
  );
  const ui = setup({ autocompleteEnabled: true });
  await ui.findByText("sk-t••••••••mple");
  expect(ipc.settingsKeyMasks).toHaveBeenCalledWith(
    "terax-ai",
    expect.arrayContaining(["openai-api-key"]),
  );

  fireEvent.click(ui.getByRole("button", { name: "Chat model" }));
  flush();
  fireEvent.click(
    await screen.findByRole("menuitem", { name: /^GPT-5\.4 nano/ }),
  );
  expect(ipc.settingsUpdate).toHaveBeenCalledWith(
    { defaultModelId: "gpt-5.4-nano" },
    null,
  );

  fireEvent.click(ui.getByRole("button", { name: "Completion model" }));
  flush();
  fireEvent.click(
    await screen.findByRole("menuitem", { name: /^GPT-5\.4 nano/ }),
  );
  expect(ipc.settingsUpdate).toHaveBeenCalledWith(
    { autocompleteProvider: "openai", autocompleteModelId: "gpt-5.4-nano" },
    null,
  );
});

it("can replace a saved Cerebras model in both dropdowns", async () => {
  ipc.settingsKeyMasks.mockImplementation((_service, accounts: string[]) =>
    Promise.resolve(
      accounts.map((account) =>
        account === "cerebras-api-key" ? "csk-••••" : null,
      ),
    ),
  );
  const ui = setup({
    defaultModelId: "qwen-3-32b",
    autocompleteEnabled: true,
    autocompleteModelId: "qwen-3-32b",
  });
  await ui.findByText("csk-••••");
  for (const label of ["Chat model", "Completion model"]) {
    const trigger = ui.getByRole("button", { name: label });
    expect(trigger.textContent).toContain("Legacy");
    fireEvent.click(trigger);
    flush();
    expect(screen.queryByRole("menuitem", { name: /^Qwen 3 32B/ })).toBeNull();
    const choices = await screen.findAllByRole<HTMLButtonElement>("menuitem", {
      name: /^Qwen 3\.8 27B/,
    });
    const connected = choices.filter((item) => !item.disabled);
    expect(connected).toHaveLength(1);
    fireEvent.click(connected[0]);
    flush();
  }
  expect(ipc.settingsUpdate).toHaveBeenCalledWith(
    { defaultModelId: "qwen-3.8-27b" },
    null,
  );
  expect(ipc.settingsUpdate).toHaveBeenCalledWith(
    { autocompleteProvider: "cerebras", autocompleteModelId: "qwen-3.8-27b" },
    null,
  );
});

it("selects a configured custom endpoint as the chat model", async () => {
  const ui = setup({
    customEndpoints: [
      {
        id: "local",
        name: "Local chat",
        baseURL: "http://localhost:8080/v1",
        modelId: "chat",
        contextLimit: 128000,
      },
    ],
  });
  fireEvent.click(await ui.findByRole("button", { name: "Chat model" }));
  flush();
  fireEvent.click(await screen.findByRole("menuitem", { name: /Local chat/ }));
  expect(ipc.settingsUpdate).toHaveBeenCalledWith(
    { defaultModelId: "compat-local" },
    null,
  );
});

it("selects Bedrock by profile without a base URL, API key or model probe", async () => {
  const ui = setup();
  fireEvent.click(await ui.findByRole("button", { name: "Add provider" }));
  flush();
  fireEvent.click(
    await screen.findByRole("menuitem", { name: "Amazon Bedrock" }),
  );
  expect(ipc.settingsEditEndpoint).toHaveBeenCalledWith(
    expect.any(String),
    { kind: "addBedrock" },
    false,
  );
  const endpoint = {
    id: "aws",
    name: "Amazon Bedrock",
    baseURL: "",
    modelId: "openai.gpt-oss-20b-1:0",
    bedrock: { profile: "", region: "us-east-1" },
    contextLimit: 128000,
  };
  ui.patch({ customEndpoints: [endpoint] });
  expect(ui.queryByLabelText("API key")).toBeNull();
  expect(ui.queryByLabelText("Base URL")).toBeNull();
  expect(
    ui.getByRole<HTMLButtonElement>("button", { name: "Chat model" }).disabled,
  ).toBe(true);
  commit(ui.getByLabelText("AWS profile"), "work");
  expect(ipc.settingsEditEndpoint).toHaveBeenCalledWith(
    "aws",
    { kind: "awsProfile", value: "work" },
    false,
  );
  commit(ui.getByLabelText("AWS Region"), "us-west-2");
  expect(ipc.settingsEditEndpoint).toHaveBeenCalledWith(
    "aws",
    { kind: "awsRegion", value: "us-west-2" },
    false,
  );
  ui.patch({
    customEndpoints: [
      { ...endpoint, bedrock: { profile: "work", region: "us-west-2" } },
    ],
  });
  fireEvent.click(ui.getByRole("button", { name: "Chat model" }));
  flush();
  fireEvent.click(
    await screen.findByRole("menuitem", { name: /Amazon Bedrock/ }),
  );
  expect(ipc.settingsUpdate).toHaveBeenCalledWith(
    { defaultModelId: "compat-aws" },
    null,
  );
  fireEvent.click(ui.getByRole("button", { name: "Remove endpoint" }));
  await waitFor(() =>
    expect(ipc.settingsEditEndpoint).toHaveBeenCalledWith(
      "aws",
      { kind: "remove" },
      true,
    ),
  );
  expect(ipc.settingsKeyMasks.mock.calls.flat(2)).not.toContain(
    "compat-aws-api-key",
  );
  expect(ipc.secretsSet).not.toHaveBeenCalled();
  expect(ipc.secretsDelete).not.toHaveBeenCalled();
  expect(ipc.lmPing).not.toHaveBeenCalled();
});

it("removes an endpoint after deleting its credential", async () => {
  const ui = setup({
    customEndpoints: [
      {
        id: "custom",
        name: "Custom",
        baseURL: "",
        modelId: "model",
        contextLimit: 128000,
      },
    ],
  });

  fireEvent.click(await ui.findByRole("button", { name: "Remove endpoint" }));
  await waitFor(() => expect(ipc.settingsEditEndpoint).toHaveBeenCalled());
  expect(ipc.settingsEditEndpoint).toHaveBeenCalledWith(
    "custom",
    { kind: "remove" },
    true,
  );
  expect(ipc.secretsDelete.mock.invocationCallOrder[0]).toBeLessThan(
    ipc.settingsEditEndpoint.mock.invocationCallOrder[0],
  );

  ui.patch({ customEndpoints: [] });
  expect(ui.queryByRole("button", { name: "Remove endpoint" })).toBeNull();
});
