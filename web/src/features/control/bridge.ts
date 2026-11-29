import { commands, type FrontendResponse_Deserialize } from "@/core/commands";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { createEffect } from "solid-js";
import { createReadinessQueue } from "./lib/readiness";

type ControlContext = {
  window_id: "main";
  space_id: string;
  tab_id: number | null;
  pane_id: number | null;
  source: "caller" | "active";
};

type ControlRequest = {
  id: string;
  method: string;
  params: unknown;
  context: ControlContext;
};

type Options = {
  ready(): boolean;
  navigate(tabId: number, line: number, focus: boolean): void;
};

class RequestError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

function parseOpenRequest(params: unknown) {
  if (typeof params !== "object" || params === null) {
    throw new RequestError("invalid_params", "open parameters are required");
  }
  const {
    path,
    line,
    column,
    focus = true,
  } = params as Record<string, unknown>;
  if (typeof path !== "string" || path.length === 0) {
    throw new RequestError("invalid_params", "open path is required");
  }
  if (
    line !== undefined &&
    (typeof line !== "number" || !Number.isSafeInteger(line) || line < 1)
  ) {
    throw new RequestError("invalid_params", "line must be a positive integer");
  }
  if (column !== undefined) {
    throw new RequestError(
      "unsupported_parameter",
      "column targeting is not supported yet",
    );
  }
  if (typeof focus !== "boolean") {
    throw new RequestError("invalid_params", "focus must be a boolean");
  }
  return { path, line, focus };
}

const setFrontendReady = createReadinessQueue((ready) =>
  commands.controlFrontendReady(ready),
);

async function handleRequest(
  request: ControlRequest,
  navigate: Options["navigate"],
): Promise<FrontendResponse_Deserialize> {
  const { method, params, context } = request;
  if (method === "identify") return { ok: true, result: context };
  if (method !== "open") {
    throw new RequestError(
      "unknown_method",
      `unsupported frontend method '${method}'`,
    );
  }

  const { path, line, focus } = parseOpenRequest(params);
  let focused = false;
  if (focus) {
    const window = getCurrentWindow();
    try {
      await window.show();
      await window.setFocus();
      focused = true;
    } catch (error) {
      console.warn("[terax] could not focus control target:", error);
    }
  }
  const tabId = await commands.workspaceCommand({
    kind: "openTab",
    spaceId: context.space_id,
    activate: focus,
    tab: { kind: "editor", path, pin: true },
  });
  if (tabId === null)
    throw new RequestError(
      "open_failed",
      "Terax could not create an editor tab",
    );
  if (line !== undefined) navigate(tabId, line, focus);
  return {
    ok: true,
    result: {
      path,
      line: line ?? null,
      tab_id: tabId,
      space_id: context.space_id,
      focus_requested: focus,
      focused,
    },
  };
}

export function installControlBridge(options: Options): void {
  createEffect(options.ready, (ready) => {
    if (!ready) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;

    async function respond(request: ControlRequest) {
      let response: FrontendResponse_Deserialize;
      try {
        response = await handleRequest(request, options.navigate);
      } catch (error) {
        response = {
          ok: false,
          error:
            error instanceof RequestError
              ? { code: error.code, message: error.message }
              : { code: "frontend_error", message: String(error) },
        };
      }

      try {
        if (!(await commands.controlRespond(request.id, response))) {
          console.warn(`[terax] control response expired: ${request.id}`);
        }
      } catch (error) {
        console.error("[terax] control response failed:", error);
      }
    }

    void listen<ControlRequest>("terax:control-request", (event) => {
      if (!disposed) void respond(event.payload);
    })
      .then((stop) => {
        if (disposed) {
          stop();
          return;
        }
        unlisten = stop;
        return setFrontendReady(true);
      })
      .catch((error) =>
        console.error("[terax] control bridge setup failed:", error),
      );

    return () => {
      disposed = true;
      unlisten?.();
      void setFrontendReady(false).catch((error) => {
        console.error("[terax] control bridge cleanup failed:", error);
      });
    };
  });
}
