// One chunk for the sidebar panels behind Files and the diff opened from them.
// They share most of their helpers, so together they ship about 2 kB less.
export { AgentsView } from "@/features/agents/AgentsView";
export { GitDiffPane } from "@/features/git-diff";
export { SourceControlPanel } from "@/features/source-control";
