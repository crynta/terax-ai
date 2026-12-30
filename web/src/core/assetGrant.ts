import {
  commands,
  type EditorFileVersion,
  type WorkspaceEnv,
} from "@/core/commands";
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  type Accessor,
  createEffect,
  createMemo,
  createSignal,
} from "solid-js";

type Grant = { token: string } | { error: string };

export function createAssetGrant(
  path: Accessor<string | null>,
  workspace: Accessor<WorkspaceEnv | null>,
  pdfVersion?: Accessor<EditorFileVersion | undefined>,
) {
  const [attempt, setAttempt] = createSignal(0);
  const stablePath = createMemo(path);
  const request = createMemo(() => ({
    path: stablePath(),
    workspace: workspace(),
    pdfVersion: pdfVersion?.() ?? null,
    attempt: attempt(),
  }));
  const [settled, setSettled] = createSignal<{
    request: ReturnType<typeof request>;
    grant: Grant;
  }>();
  const current = createMemo(() => {
    const result = settled();
    return result?.request === request() ? result.grant : undefined;
  });

  createEffect(request, (scope) => {
    if (!scope.path) {
      setSettled(undefined);
      return;
    }

    let disposed = false;
    let token: string | undefined;
    const revoke = (value: string) => {
      void commands.assetRevoke(value).catch(console.error);
    };
    setSettled(undefined);
    const pending = commands.assetGrant(
      scope.path,
      scope.workspace,
      scope.pdfVersion,
    );
    void pending.then(
      (value) => {
        if (disposed) {
          revoke(value);
          return;
        }
        token = value;
        setSettled({ request: scope, grant: { token } });
      },
      (error: unknown) => {
        if (!disposed)
          setSettled({ request: scope, grant: { error: String(error) } });
      },
    );

    return () => {
      disposed = true;
      if (token) revoke(token);
    };
  });

  return {
    urlFor(asset: string): string | null {
      const grant = current();
      return grant && "token" in grant
        ? `${convertFileSrc(asset)}?token=${encodeURIComponent(grant.token)}`
        : null;
    },
    error: () => {
      const grant = current();
      return grant && "error" in grant ? grant.error : null;
    },
    retry: () => {
      setAttempt((value) => value + 1);
    },
  };
}
