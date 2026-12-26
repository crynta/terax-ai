import { loadChatMarkdown } from "@/features/chat";
import { itemDoor } from "@/features/github/door";
import { Loading, lazy } from "solid-js";

const ChatMarkdown = lazy(loadChatMarkdown, { export: "ChatMarkdown" });

/** What an agent answered. HTML stays text, and nothing loads by itself. */
export function AnswerText(props: { text: string; folder?: string | null }) {
  const items = itemDoor(() => props.folder);
  return (
    <Loading>
      <ChatMarkdown text={props.text} items={items} />
    </Loading>
  );
}
