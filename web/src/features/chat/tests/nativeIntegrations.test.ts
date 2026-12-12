import { describe, expect, it, vi } from "vitest";
import { createNativeAiIntegrations } from "../nativeIntegrations";

const request = {
  prefix: "fn main(",
  suffix: " {}",
  filename: "/repo/src/main.rs",
  language: "rust",
  indentUnit: "    ",
};

function fixture() {
  const native = {
    aiGenerateCommitMessage: vi.fn(async () => "fix(editor): preserve text"),
    aiCompleteInline: vi.fn(async () => ")"),
    aiCancelInline: vi.fn(async () => null),
    aiApprovalDecision: vi.fn(async () => null),
    workspaceCommand: vi.fn(async () => 1),
    aiPlanDecision: vi.fn(async () => ({
      id: "edit-1",
      kind: "write_file",
      path: "/repo/src/main.rs",
      originalContent: "",
      proposedContent: "()",
      isNewFile: false,
    })),
  };
  return { native, integrations: createNativeAiIntegrations(native) };
}

describe("native AI integrations", () => {
  it("passes the repository and selected model to commit generation", async () => {
    const { native, integrations } = fixture();
    const workspace = { kind: "wsl", distro: "Debian" } as const;
    await expect(
      integrations.generateCommitMessage("/repo", workspace, "gpt-5.4-mini"),
    ).resolves.toBe("fix(editor): preserve text");
    expect(native.aiGenerateCommitMessage).toHaveBeenCalledWith(
      "/repo",
      "gpt-5.4-mini",
      workspace,
    );
  });

  it("cancels the matching native request and suppresses a stale response", async () => {
    const { native, integrations } = fixture();
    let finish!: (text: string) => void;
    native.aiCompleteInline.mockImplementationOnce(
      () =>
        new Promise<string>((resolve) => {
          finish = resolve;
        }),
    );
    const controller = new AbortController();
    const run = integrations.inlineCompletion({ kind: "local" });
    const result = run(request, controller.signal);
    const requestId = expect.any(String);
    expect(native.aiCompleteInline).toHaveBeenCalledWith({
      requestId,
      path: request.filename,
      prefix: request.prefix,
      suffix: request.suffix,
      language: request.language,
      indentUnit: request.indentUnit,
      workspace: { kind: "local" },
    });
    controller.abort();
    expect(native.aiCancelInline).toHaveBeenCalledWith(requestId);
    finish(")");
    await expect(result).resolves.toBe("");
    await expect(run(request, controller.signal)).resolves.toBe("");
    expect(native.aiCompleteInline).toHaveBeenCalledTimes(1);
  });

  it("routes live approvals and queued writes and preserves the conflict path", async () => {
    const { native, integrations } = fixture();
    const conflict =
      "file changed during AI write; displaced version saved at /repo/displaced";
    native.aiPlanDecision.mockRejectedValueOnce(conflict);
    await integrations.reviewEdit(
      { kind: "approval", sessionId: "session", id: "approval-1" },
      false,
    );
    await expect(
      integrations.reviewEdit(
        { kind: "plan", sessionId: "session", id: "edit-1" },
        true,
      ),
    ).rejects.toBe(conflict);
    expect(native.aiApprovalDecision).toHaveBeenCalledWith(
      "session",
      "approval-1",
      false,
    );
    expect(native.aiPlanDecision).toHaveBeenCalledWith(
      "session",
      "edit-1",
      true,
      null,
    );
  });

  it("resolves the original review scope from the editor tab and applies status only on success", async () => {
    const { native, integrations } = fixture();
    const workspace = { kind: "wsl", distro: "Debian" } as const;
    const review = integrations.reviewedWrites((id) =>
      id === "space:one" ? workspace : undefined,
    );
    const edit = await native.aiPlanDecision();
    await review.open("space:one", "session", edit);
    const approvalId = "plan:session:edit-1:space%3Aone";
    expect(native.workspaceCommand).toHaveBeenCalledWith({
      kind: "openTab",
      spaceId: "space:one",
      activate: true,
      tab: {
        kind: "aiDiff",
        approvalId,
        path: edit.path,
        originalContent: edit.originalContent,
        proposedContent: edit.proposedContent,
        isNewFile: false,
      },
    });
    native.aiPlanDecision.mockRejectedValueOnce(
      "displaced version saved at /repo/displaced",
    );
    await expect(review.decide(approvalId, true)).rejects.toContain(
      "/repo/displaced",
    );
    expect(native.workspaceCommand).toHaveBeenCalledTimes(1);
    await review.decide(approvalId, false);
    expect(native.aiPlanDecision).toHaveBeenLastCalledWith(
      "session",
      "edit-1",
      false,
      workspace,
    );
    expect(native.workspaceCommand).toHaveBeenLastCalledWith({
      kind: "setAiDiffStatus",
      approvalId,
      status: "rejected",
    });
  });
});
