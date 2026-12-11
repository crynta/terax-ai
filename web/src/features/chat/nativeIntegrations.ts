import { commands as chatCommands } from "@/core/chatBindings";
import {
  commands,
  type QueuedEdit_Serialize,
  type WorkspaceEnv,
} from "@/core/commands";
import type { CompletionRequest } from "@/features/editor";

type NativeReview = {
  id: string;
  sessionId: string;
} & ({ kind: "approval" } | { kind: "plan"; workspace?: WorkspaceEnv });

type IntegrationCommands = Pick<
  typeof commands & typeof chatCommands,
  | "aiGenerateCommitMessage"
  | "aiCompleteInline"
  | "aiCancelInline"
  | "aiApprovalDecision"
  | "aiPlanDecision"
  | "workspaceCommand"
>;

const validId = (id: string) => /^[a-zA-Z0-9_-]{1,128}$/.test(id);

export function createNativeAiIntegrations(
  native: IntegrationCommands = { ...commands, ...chatCommands },
) {
  const integrations = {
    generateCommitMessage(
      repoRoot: string,
      workspace?: WorkspaceEnv,
      modelId?: string,
    ) {
      return native.aiGenerateCommitMessage(
        repoRoot,
        modelId ?? null,
        workspace ?? null,
      );
    },

    inlineCompletion(workspace?: WorkspaceEnv) {
      return async (request: CompletionRequest, signal: AbortSignal) => {
        if (!request.filename || signal.aborted) return "";
        const requestId = crypto.randomUUID();
        const cancel = () => {
          void native.aiCancelInline(requestId).catch(() => {});
        };
        signal.addEventListener("abort", cancel, { once: true });
        try {
          const text = await native.aiCompleteInline({
            requestId,
            path: request.filename,
            prefix: request.prefix,
            suffix: request.suffix,
            language: request.language,
            indentUnit: request.indentUnit,
            workspace: workspace ?? null,
          });
          return signal.aborted ? "" : text;
        } catch (error) {
          if (signal.aborted) return "";
          throw error;
        } finally {
          signal.removeEventListener("abort", cancel);
        }
      };
    },

    async reviewEdit(review: NativeReview, approved: boolean): Promise<void> {
      if (review.kind === "approval") {
        await native.aiApprovalDecision(review.sessionId, review.id, approved);
      } else {
        await native.aiPlanDecision(
          review.sessionId,
          review.id,
          approved,
          review.workspace ?? null,
        );
      }
    },

    reviewedWrites(
      workspaceForSpace: (spaceId: string) => WorkspaceEnv | undefined,
    ) {
      return {
        async open(
          spaceId: string,
          sessionId: string,
          edit: QueuedEdit_Serialize,
        ) {
          if (
            !workspaceForSpace(spaceId) ||
            !validId(sessionId) ||
            !validId(edit.id)
          ) {
            throw new Error("Invalid workspace or queued edit");
          }
          await native.workspaceCommand({
            kind: "openTab",
            spaceId,
            activate: true,
            tab: {
              kind: "aiDiff",
              path: edit.path,
              originalContent: edit.originalContent,
              proposedContent: edit.proposedContent,
              approvalId: `plan:${sessionId}:${edit.id}:${encodeURIComponent(spaceId)}`,
              isNewFile: edit.isNewFile,
            },
          });
        },

        async decide(approvalId: string, approved: boolean) {
          const [kind, sessionId, id, space, ...extra] = approvalId.split(":");
          if (
            kind !== "plan" ||
            !validId(sessionId ?? "") ||
            !validId(id ?? "") ||
            !space ||
            extra.length
          ) {
            throw new Error("Invalid queued edit reference");
          }
          const workspace = workspaceForSpace(decodeURIComponent(space));
          if (!workspace)
            throw new Error("The review workspace is unavailable");
          await integrations.reviewEdit(
            { kind, sessionId, id, workspace },
            approved,
          );
          await native.workspaceCommand({
            kind: "setAiDiffStatus",
            approvalId,
            status: approved ? "approved" : "rejected",
          });
        },
      };
    },
  };
  return integrations;
}

export const nativeAiIntegrations = createNativeAiIntegrations();
