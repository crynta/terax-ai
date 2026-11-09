import { invoke } from "@tauri-apps/api/core";
import {
  currentWorkspaceEnv,
  fsFor,
  type WorkspaceEnv,
} from "@/modules/workspace";

export type ReadResult =
  | { kind: "text"; content: string; size: number }
  | { kind: "binary"; size: number }
  | { kind: "toolarge"; size: number; limit: number };

export type DirEntry = {
  name: string;
  kind: "file" | "dir" | "symlink";
  size: number;
  mtime: number;
  gitignored: boolean;
};

export type CommandOutput = {
  stdout: string;
  stderr: string;
  exit_code: number | null;
  timed_out: boolean;
  truncated: boolean;
};

type GrepHit = {
  path: string;
  rel: string;
  line: number;
  text: string;
};

export type GrepResponse = {
  hits: GrepHit[];
  truncated: boolean;
  files_scanned: number;
};

type GlobHit = { path: string; rel: string };
export type GlobResponse = { hits: GlobHit[]; truncated: boolean };


const PROJECT_MEMORY_MAX_BYTES = 32 * 1024;

// Remote hosts are not in the local workspace registry; the SSH provider is the
// agent's read-only path there, so project memory follows it with the same cap.
async function readRemoteProjectMemory(
  path: string,
  workspace: WorkspaceEnv,
): Promise<string | null> {
  const r = await fsFor(workspace).readFile(path);
  if (r.kind !== "text") return null;
  return r.content.length > PROJECT_MEMORY_MAX_BYTES
    ? r.content.slice(0, PROJECT_MEMORY_MAX_BYTES)
    : r.content;
}

export function createNative(getEnv: () => WorkspaceEnv) {
  return {
    workspaceCurrentDir: () => invoke<string>("workspace_current_dir"),
    workspaceAuthorize: (path: string, env?: WorkspaceEnv) =>
      invoke<string>("workspace_authorize", {
        path,
        workspace: env ?? getEnv(),
      }),
    readProjectMemory: (
      root: string,
      checkedPath: string,
      workspace: WorkspaceEnv = getEnv(),
    ) =>
      workspace.kind === "ssh"
        ? readRemoteProjectMemory(checkedPath, workspace)
        : invoke<string | null>("fs_read_project_memory", {
            root,
            checkedPath,
            workspace,
          }),
    readFile: (path: string) => {
      const env = getEnv();
      return env.kind === "ssh"
        ? fsFor(env).readFile(path)
        : invoke<ReadResult>("ai_read_file", { path, workspace: env });
    },
    writeFile: (path: string, content: string) =>
      fsFor(getEnv())
        .writeFile(path, content)
        .then(() => undefined),
    canonicalize: (path: string, workspace: WorkspaceEnv = getEnv()) =>
      fsFor(workspace).canonicalize(path),
    createFile: (path: string) => fsFor(getEnv()).createFile(path),
    createDir: (path: string) => fsFor(getEnv()).createDir(path),
    // AI tooling never sees dot-prefixed entries regardless of the user's
    // explorer preference: keeps .git / .env / .ssh out of agent context.
    readDir: (path: string) => {
      const env = getEnv();
      return env.kind === "ssh"
        ? fsFor(env).readDir(path, { showHidden: false })
        : invoke<DirEntry[]>("ai_read_dir", {
            path,
            showHidden: false,
            workspace: env,
          });
    },
    grep: (params: {
      pattern: string;
      root: string;
      glob?: string[];
      caseInsensitive?: boolean;
      maxResults?: number;
    }) => {
      const env = getEnv();
      const args = {
        pattern: params.pattern,
        root: params.root,
        glob: params.glob ?? null,
        caseInsensitive: params.caseInsensitive ?? null,
        maxResults: params.maxResults ?? null,
      };
      return env.kind === "ssh"
        ? fsFor(env).grep(args)
        : invoke<GrepResponse>("ai_grep", { ...args, workspace: env });
    },
    glob: (params: { pattern: string; root: string; maxResults?: number }) => {
      const env = getEnv();
      const args = {
        pattern: params.pattern,
        root: params.root,
        maxResults: params.maxResults ?? null,
      };
      return env.kind === "ssh"
        ? fsFor(env).glob(args)
        : invoke<GlobResponse>("ai_glob", { ...args, workspace: env });
    },
    runCommand: (command: string, cwd?: string | null, timeoutSecs?: number) =>
      invoke<CommandOutput>("shell_run_command", {
        command,
        cwd: cwd ?? null,
        timeoutSecs: timeoutSecs ?? null,
        workspace: getEnv(),
      }),

    shellSessionOpen: (cwd?: string | null) =>
      invoke<number>("shell_session_open", {
        cwd: cwd ?? null,
        workspace: getEnv(),
      }),
    shellSessionRun: (
      id: number,
      command: string,
      cwd?: string | null,
      timeoutSecs?: number,
    ) =>
      invoke<{
        stdout: string;
        stderr: string;
        exit_code: number | null;
        timed_out: boolean;
        truncated: boolean;
        cwd_after: string;
      }>("shell_session_run", {
        id,
        command,
        cwd: cwd ?? null,
        timeoutSecs: timeoutSecs ?? null,
        workspace: getEnv(),
      }),
    shellSessionClose: (id: number) =>
      invoke<void>("shell_session_close", { id }),
    shellBgSpawn: (command: string, cwd?: string | null) =>
      invoke<number>("shell_bg_spawn", {
        command,
        cwd: cwd ?? null,
        workspace: getEnv(),
      }),
    shellBgLogs: (handle: number, sinceOffset?: number) =>
      invoke<{
        bytes: string;
        next_offset: number;
        dropped: number;
        exited: boolean;
        exit_code: number | null;
      }>("shell_bg_logs", { handle, sinceOffset: sinceOffset ?? null }),
    shellBgKill: (handle: number) => invoke<void>("shell_bg_kill", { handle }),
    shellBgList: () =>
      invoke<
        {
          handle: number;
          command: string;
          cwd: string | null;
          started_at_ms: number;
          exited: boolean;
          exit_code: number | null;
        }[]
      >("shell_bg_list"),
  };
}

export type Native = ReturnType<typeof createNative>;

export const native = createNative(currentWorkspaceEnv);
