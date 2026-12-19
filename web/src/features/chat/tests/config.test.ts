// @vitest-environment node
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  compatModelIdForEndpoint,
  endpointContextLimit,
  endpointIdFromCompatModel,
  estimateCost,
  getAutocompleteEligibleModels,
  getModelContextLimit,
  getPickerModels,
  isCompatModelId,
  migrateLegacyCompatEndpoint,
  modelKeepsReasoning,
  modelSupportsTemperature,
  modelUsesReasoningTokens,
  MODELS,
  MODEL_CONTEXT_LIMITS,
  MODEL_PRICING,
  resolveModel,
  type CustomEndpoint,
} from "../config";

const endpoint: CustomEndpoint = {
  id: "ab12cd34",
  name: "My LLM",
  baseURL: "https://api.example.com/v1",
  modelId: "llama-3.3-70b",
  contextLimit: 64_000,
};

describe("compat model id helpers", () => {
  it("round-trips endpoint id through the synthetic model id", () => {
    const mid = compatModelIdForEndpoint(endpoint.id);
    expect(isCompatModelId(mid)).toBe(true);
    expect(endpointIdFromCompatModel(mid)).toBe(endpoint.id);
  });

  it("treats static model ids as non-compat", () => {
    expect(isCompatModelId("gpt-5.4-mini")).toBe(false);
    expect(endpointIdFromCompatModel("gpt-5.4-mini")).toBe("");
  });
});

describe("current picker models", () => {
  it.each([
    // Model, provider, context limit and input/output/cached input per million tokens.
    ["gpt-6.3-astra", "openai", 1_050_000, 8, 40, 0.4],
    ["gpt-6.2-sol", "openai", 1_050_000, 2, 10, 0.1],
    ["gpt-6.1-terra", "openai", 1_050_000, 1, 5, 0.05],
    ["gpt-6-luna", "openai", 1_050_000, 0.1, 0.5, 0.01],
    ["gpt-6.2-astra", "openai", 1_050_000, 8, 40, 0.4],
    ["claude-fable-5-2", "anthropic", 1_000_000, 8, 40, 0.2],
    ["claude-opus-5-5", "anthropic", 1_000_000, 4, 20, 0.2],
    ["claude-sonnet-5-5", "anthropic", 1_000_000, 2, 10, 0.1],
    ["claude-haiku-5-5", "anthropic", 1_000_000, 0.1, 0.5, 0.01],
    ["gemini-4-neon", "google", 1_048_576, 3, 15, 0.15],
    ["grok-4.7", "xai", 500_000, 2, 6, 0.5],
    ["mistral-large-4-0", "mistral", 1_000_000, 0.7, 2.1, 0.07],
    ["mistral-small-latest", "mistral", 256_000, 0.15, 0.6, undefined],
    ["qwen-3.8-27b", "cerebras", 65_536, 0.99, 1.49, undefined],
    ["inkling-2-small", "cerebras", 262_144, 0.19, 1.5, undefined],
  ] as const)(
    "offers %s with its published limits and base rates",
    (id, provider, limit, input, output, cacheRead) => {
      const model = resolveModel(id);
      expect(getPickerModels()).toContain(model);
      expect(model.provider).toBe(provider);
      expect(getModelContextLimit(id)).toBe(limit);
      expect(MODEL_PRICING[id]).toEqual({ input, output, cacheRead });
      expect(modelUsesReasoningTokens(provider, id)).toBe(true);
      expect(modelSupportsTemperature(provider, id)).toBe(
        provider !== "openai" && provider !== "anthropic",
      );
    },
  );
});

describe("resolveModel", () => {
  it("resolves a compat model id against its endpoint", () => {
    const mid = compatModelIdForEndpoint(endpoint.id);
    const info = resolveModel(mid, [endpoint]);
    expect(info.provider).toBe("openai-compatible");
    expect(info.id).toBe(mid);
    expect(info.label).toBe(endpoint.modelId);
  });

  it("falls back to a placeholder when the endpoint is gone", () => {
    const info = resolveModel(compatModelIdForEndpoint("missing"), []);
    expect(info.provider).toBe("openai-compatible");
  });

  it("resolves a static model id from the registry", () => {
    expect(resolveModel("gpt-5.4-mini").provider).toBe("openai");
  });

  it.each([
    ["gpt-5.6", "openai"],
    ["gpt-5.6-terra", "openai"],
    ["gpt-5.6-luna", "openai"],
    ["claude-fable-5", "anthropic"],
    ["claude-sonnet-5", "anthropic"],
    ["grok-4.5", "xai"],
  ] as const)("resolves current model %s through %s", (modelId, provider) => {
    expect(resolveModel(modelId).provider).toBe(provider);
  });

  it("throws on an unknown static model id", () => {
    expect(() => resolveModel("nope-not-real")).toThrow();
  });
});

describe("getModelContextLimit", () => {
  it("uses the per-endpoint override for compat models", () => {
    const mid = compatModelIdForEndpoint(endpoint.id);
    expect(getModelContextLimit(mid, endpoint.contextLimit)).toBe(64_000);
  });

  it("reads the static table for known models", () => {
    expect(getModelContextLimit("claude-opus-4-7")).toBe(1_000_000);
  });

  it.each([
    ["gpt-5.6", 1_050_000],
    ["gpt-5.6-terra", 1_050_000],
    ["gpt-5.6-luna", 1_050_000],
    ["claude-fable-5", 1_000_000],
    ["claude-sonnet-5", 1_000_000],
    ["grok-4.5", 500_000],
  ] as const)("uses the published context limit for %s", (modelId, limit) => {
    expect(getModelContextLimit(modelId)).toBe(limit);
  });
});

describe("endpointContextLimit", () => {
  it("returns the limit of the endpoint behind a compat model id", () => {
    const mid = compatModelIdForEndpoint(endpoint.id);
    expect(endpointContextLimit(mid, [endpoint])).toBe(64_000);
    expect(
      endpointContextLimit(compatModelIdForEndpoint("missing"), [endpoint]),
    ).toBeUndefined();
  });

  it("ignores endpoints for static model ids and unset limits", () => {
    expect(endpointContextLimit("claude-opus-4-7", [endpoint])).toBeUndefined();
    const mid = compatModelIdForEndpoint(endpoint.id);
    expect(
      endpointContextLimit(mid, [{ ...endpoint, contextLimit: null }]),
    ).toBeUndefined();
    expect(endpointContextLimit(mid, undefined)).toBeUndefined();
  });
});

describe("current model pricing", () => {
  it.each([
    ["gpt-5.6", 5, 30, 0.5],
    ["gpt-5.6-terra", 2, 12, 0.2],
    ["gpt-5.6-luna", 0.2, 1.2, 0.02],
    ["claude-fable-5", 10, 50, 1],
    ["claude-sonnet-5", 2, 10, 0.2],
    ["grok-4.5", 2, 6, 0.3],
  ] as const)(
    "uses the published token pricing for %s",
    (modelId, input, output, cacheRead) => {
      expect(MODEL_PRICING[modelId]).toEqual({ input, output, cacheRead });
    },
  );
});

describe("modelKeepsReasoning", () => {
  it("keeps reasoning for compat endpoints (freeform provider)", () => {
    const info = resolveModel(compatModelIdForEndpoint(endpoint.id), [
      endpoint,
    ]);
    expect(modelKeepsReasoning(info)).toBe(true);
  });

  it("drops reasoning for plain non-reasoning models", () => {
    expect(modelKeepsReasoning(resolveModel("gpt-5.4-mini"))).toBe(false);
  });

  it("keeps reasoning for tagged reasoning models", () => {
    expect(modelKeepsReasoning(resolveModel("claude-opus-4-7"))).toBe(true);
  });
});

describe("model sampling capabilities", () => {
  it.each([
    ["openai", "gpt-5.4-nano"],
    ["openai", "gpt-5.6"],
    ["anthropic", "claude-fable-5"],
    ["anthropic", "claude-sonnet-5"],
  ] as const)("omits temperature for %s/%s", (provider, modelId) => {
    expect(modelSupportsTemperature(provider, modelId)).toBe(false);
  });

  it("keeps temperature for models that accept sampling parameters", () => {
    expect(modelSupportsTemperature("openai", "gpt-4.1-mini")).toBe(true);
    expect(modelSupportsTemperature("xai", "grok-4.5")).toBe(true);
  });

  it("defaults unknown provider models to temperature support", () => {
    expect(modelSupportsTemperature("openai-compatible", "custom-model")).toBe(
      true,
    );
  });

  it.each([
    ["openai", "gpt-5.4-nano"],
    ["openai", "gpt-5.6-luna"],
    ["anthropic", "claude-sonnet-5"],
    ["xai", "grok-4.5"],
    ["groq", "openai/gpt-oss-20b"],
  ] as const)(
    "allocates a reasoning output budget for %s/%s",
    (provider, modelId) => {
      expect(modelUsesReasoningTokens(provider, modelId)).toBe(true);
    },
  );
});

describe("migrateLegacyCompatEndpoint", () => {
  it("migrates a fully configured legacy endpoint", () => {
    const out = migrateLegacyCompatEndpoint(
      "https://api.example.com/v1",
      "llama-3.3-70b",
      32_000,
      "fixedid1",
    );
    expect(out).toHaveLength(1);
    expect(out[0]).toMatchObject({
      id: "fixedid1",
      baseURL: "https://api.example.com/v1",
      modelId: "llama-3.3-70b",
      contextLimit: 32_000,
    });
  });

  it("skips migration when base URL or model id is missing", () => {
    expect(migrateLegacyCompatEndpoint("", "m", 1, "x")).toEqual([]);
    expect(migrateLegacyCompatEndpoint("u", "  ", 1, "x")).toEqual([]);
  });
});

describe("model catalog invariants", () => {
  const allIds: string[] = MODELS.map((m) => m.id);

  it("matches the native provider routes and sorted settings allowlist", () => {
    const crates = new URL("../../../../../src-tauri/crates/", import.meta.url);
    const wire = readFileSync(
      new URL("terax-ai/src/wire/catalogue.rs", crates),
      "utf8",
    );
    const settings = readFileSync(
      new URL("terax-state/src/settings/model_ids.rs", crates),
      "utf8",
    );
    const routes = wire.matchAll(
      /ModelInfo\s*\{\s*id:\s*"([^"]+)",\s*provider:\s*"([^"]+)"/g,
    );
    expect(
      Array.from(routes, ([, id, provider]) => [id, provider]).sort(),
    ).toEqual(MODELS.map(({ id, provider }) => [id, provider]).sort());
    const ids = settings.matchAll(/^\s*"([^"]+)",\s*$/gm);
    expect(Array.from(ids, ([, id]) => id)).toEqual([...allIds].sort());
    expect(new Set(allIds).size).toBe(allIds.length);
  });

  it("keeps saved IDs resolvable without offering retired models", () => {
    const completion = getAutocompleteEligibleModels();
    const choices = getPickerModels();
    for (const id of [
      "grok-build-0.1",
      "deepseek-reasoner",
      "qwen-3-32b",
      "gemini-2.5-flash",
      "codestral-latest",
    ]) {
      expect(resolveModel(id).id).toBe(id);
      expect(choices.some((model) => model.id === id)).toBe(false);
      expect(completion.some((model) => model.id === id)).toBe(false);
    }
    expect(completion.map((model) => model.id)).toEqual(
      expect.arrayContaining([
        "gpt-6-luna",
        "claude-haiku-5-5",
        "qwen-3.8-27b",
      ]),
    );
  });

  it("keeps the context-limit table free of stale catalog ids", () => {
    const stale = Object.keys(MODEL_CONTEXT_LIMITS).filter(
      (id) => !allIds.includes(id),
    );
    expect(stale).toEqual([]);
  });

  it("keeps the pricing table free of stale catalog ids", () => {
    const stale = Object.keys(MODEL_PRICING).filter(
      (id) => !allIds.includes(id),
    );
    expect(stale).toEqual([]);
  });
});

describe("estimateCost", () => {
  const usage = {
    inputTokens: 2_000_000,
    outputTokens: 1_000_000,
    cachedInputTokens: 500_000,
  };

  it("returns null without a model id or a priced model", () => {
    expect(estimateCost(undefined, usage)).toBeNull();
    expect(
      estimateCost("unknown-model", {
        inputTokens: 1,
        outputTokens: 1,
        cachedInputTokens: 0,
      }),
    ).toBeNull();
  });

  it("charges fresh tokens at input price and cached tokens at cache price", () => {
    expect(estimateCost("gpt-5.6", usage)).toBeCloseTo(37.75, 6);
  });

  it("falls back to the input price when a model has no cache-read rate", () => {
    const tokens = {
      inputTokens: 1_000_000,
      outputTokens: 0,
      cachedInputTokens: 400_000,
    };
    expect(estimateCost("gpt-oss-120b", tokens)).toBeCloseTo(0.35, 6);
  });

  it("never charges negative fresh tokens when cache exceeds input", () => {
    const over = { inputTokens: 100, outputTokens: 0, cachedInputTokens: 900 };
    expect(estimateCost("gpt-5.6", over)).toBeGreaterThanOrEqual(0);
  });
});
