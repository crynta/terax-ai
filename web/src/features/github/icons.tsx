import type { GithubCheckState, GithubState } from "@/core/commands";
import { Icon } from "@/ui/Icon";
import {
  MultiplicationSignCircleIcon,
  CheckmarkCircle02Icon,
  GitMergeIcon,
  GitPullRequestClosedIcon,
  GitPullRequestDraftIcon,
  GitPullRequestIcon,
  Loading03Icon,
  MinusSignCircleIcon,
  RecordIcon,
} from "@hugeicons/core-free-icons";
import { checksName, stateName } from "./lib/words";
import "./github.css";

const pulls = {
  open: GitPullRequestIcon,
  draft: GitPullRequestDraftIcon,
  merged: GitMergeIcon,
  closed: GitPullRequestClosedIcon,
  notPlanned: GitPullRequestClosedIcon,
};
const issues = {
  open: RecordIcon,
  draft: RecordIcon,
  merged: CheckmarkCircle02Icon,
  closed: CheckmarkCircle02Icon,
  notPlanned: MinusSignCircleIcon,
};

/** The state by shape and colour. Its name is there for everyone else. */
export const StateIcon = (props: {
  state: GithubState;
  pull: boolean;
  size?: number;
}) => (
  <span
    class="gh-state"
    role="img"
    data-state={props.state}
    data-issue={props.pull ? undefined : ""}
    aria-label={stateName[props.state]}
    title={stateName[props.state]}
  >
    <Icon
      icon={(props.pull ? pulls : issues)[props.state]}
      size={props.size ?? 14}
      strokeWidth={1.9}
    />
  </span>
);

const checks = {
  failed: MultiplicationSignCircleIcon,
  running: Loading03Icon,
  passed: CheckmarkCircle02Icon,
  skipped: MinusSignCircleIcon,
};

export const CheckIcon = (props: {
  state: GithubCheckState;
  size?: number;
  /** The words beside it say the same. */
  told?: boolean;
}) => (
  <span
    class="gh-check"
    role="img"
    data-state={props.state}
    aria-hidden={props.told ? "true" : undefined}
    aria-label={props.told ? undefined : checksName[props.state]}
    title={props.told ? undefined : checksName[props.state]}
  >
    <Icon
      icon={checks[props.state]}
      size={props.size ?? 13}
      strokeWidth={1.9}
    />
  </span>
);
