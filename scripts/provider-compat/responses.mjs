// Text-only frames from terax-ai's responses_full_history_replays_grouped_assistant_text_inline.
export const responseStream = [
  {
    type: "response.output_item.done",
    output_index: 0,
    item: {
      type: "message",
      id: "msg_final",
      role: "assistant",
      phase: "final_answer",
      content: [{ type: "output_text", text: "answer" }],
    },
  },
  { type: "response.completed", response: { id: "resp_old" } },
].map((frame) => `data: ${JSON.stringify(frame)}\n\n`).join("");
