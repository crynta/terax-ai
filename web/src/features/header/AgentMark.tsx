import { AgentGlyph } from "@/features/tabs/tabPresentation";

/** The agent icon outside the tab bar. Same glyphs, but Pi has its own drawing here. */
export function AgentMark(props: { agent: string; size: number }) {
  return (
    <AgentGlyph
      agent={props.agent || "agent"}
      size={props.size}
      class="text-muted-foreground"
      // Pi mark, from github.com/earendil-works/pi-website (MIT).
      pi="M165.29 165.29H517.36V400H400V517.36H282.65V634.72H165.29ZM282.65 282.65V400H400V282.65Z"
    />
  );
}
