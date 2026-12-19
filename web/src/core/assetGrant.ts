import { commands, type WorkspaceEnv } from "@/core/commands";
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
) {
  const [attempt, setAttempt] = createSignal(0);
  // A caller accessor can also read state that does not change the path;
  // memoize the value so the request key only moves when the path does.
  const stablePath = createMemo(path);
  const request = createMemo(() => ({
    path: stablePath(),
    workspace: workspace(),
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
    void commands.assetGrant(scope.path, scope.workspace).then(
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
