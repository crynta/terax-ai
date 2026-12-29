const CODE = /(```[\s\S]*?(?:```|$)|~~~[\s\S]*?(?:~~~|$)|`[^`\n]+`)/;
const ATTRIBUTE = (name: string) =>
  new RegExp(`\\b${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)')`, "i");

function picture(tag: string) {
  const read = (name: string) => {
    const found = ATTRIBUTE(name).exec(tag);
    return found?.[1] ?? found?.[2] ?? "";
  };
  const source = read("src");
  const label = read("alt").replace(/[[\]\n]/g, "") || "Picture";
  return /^https?:\/\/[^\s()]+$/i.test(source) ? `[${label}](${source})` : "";
}

/**
 * A description without the HTML people and bots put into it. Our Markdown
 * shows HTML as text, which nobody wants to read here. Code stays as it is.
 */
export function readable(body: string) {
  return body
    .replace(/\r\n/g, "\n")
    .split(CODE)
    .map((part, at) =>
      at % 2
        ? part
        : part
            .replace(/<!--[\s\S]*?(?:-->|$)/g, "")
            .replace(/<img\b[^>]*>/gi, picture)
            .replace(/<br\s*\/?>/gi, "\n")
            .replace(
              /<\/?(?:summary|details|p|div|h[1-6]|li|tr)\b[^>]*>/gi,
              "\n\n",
            )
            .replace(/<\/?[a-z][\w-]*(?:\s[^<>]*)?\/?>/gi, ""),
    )
    .join("")
    .replace(/\n[ \t]*\n(?:[ \t]*\n)+/g, "\n\n")
    .trim();
}
