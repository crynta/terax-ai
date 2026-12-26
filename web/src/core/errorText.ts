/** The reason a person can read, without type names and system error numbers. */
export function errorText(error: unknown): string {
  let text: string;
  if (error instanceof Error) text = error.message;
  else if (error && typeof error === "object") {
    const fields = Object.values(error).filter(
      (value) => typeof value === "string" && value,
    );
    text = fields.length ? fields.join("\n") : JSON.stringify(error);
  } else text = String(error);
  return text
    .replace(/^(?:Error: )+/, "")
    .replace(/ ?\(os error \d+\)/g, "")
    .trim();
}
