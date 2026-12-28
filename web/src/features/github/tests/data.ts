import type {
  GithubFiles_Serialize,
  GithubItem_Serialize,
  GithubPull_Serialize,
} from "@/core/commands";
import { file, patch } from "@/features/review/tests/data";

export const repo = { host: "github.com", owner: "ada", name: "harbor" };

export const check = (
  name: string,
  state: "failed" | "running" | "passed" | "skipped",
) => ({ name, workflow: "CI", state, url: `https://github.com/run/${name}` });

export const pull = (
  extra: Partial<GithubPull_Serialize> = {},
): GithubPull_Serialize => ({
  base: "main",
  head: "fix/cart",
  from: null,
  baseSha: "b1",
  headSha: "h1",
  added: 2,
  removed: 1,
  files: 1,
  checks: { state: "passed", list: [check("test", "passed")], cut: false },
  mergeable: "yes",
  allowed: true,
  methods: ["squash", "rebase"],
  ...extra,
});

export const item = (
  extra: Partial<GithubItem_Serialize> = {},
): GithubItem_Serialize => ({
  repo,
  number: 7,
  title: "Keep the cart",
  url: "https://github.com/ada/harbor/pull/7",
  state: "open",
  author: "grace",
  body: "",
  createdAt: new Date(Date.now() - 2 * 86_400_000).toISOString(),
  pull: pull(),
  comments: [],
  earlier: 0,
  ...extra,
});

export const files = (path = "src/cart.ts"): GithubFiles_Serialize => ({
  files: [file(path)],
  patches: [patch(path, [1, 1, " one", "+two"])],
  truncated: false,
});
