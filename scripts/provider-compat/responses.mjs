export function responseStream(index, text = "answer") {
  const item = {
    type: "response.output_item.done",
    output_index: 0,
    item: {
      type: "message",
      id: "msg_" + index,
      role: "assistant",
      phase: "final_answer",
      content: [{ type: "output_text", text }],
    },
  };
  const done = { type: "response.completed", response: { id: "resp_" + index } };
  return [item, done].map((frame) => `data: ${JSON.stringify(frame)}\n\n`).join("");
}
