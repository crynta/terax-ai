const ambiguous =
  "Drop absolute paths from Windows or the current WSL distribution.";

export function prepareWslDrop(paths: string[], distro: string) {
  const drives: string[] = [];
  const parts = paths.map((path) => {
    const guest = path.startsWith("/") && !path.startsWith("//");
    const value = guest ? path : path.replaceAll("\\", "/");
    if (value.split("/").some((part) => part === "." || part === ".."))
      throw new Error(ambiguous);
    if (guest) return path;
    const share =
      /^\/\/(?:\?\/UNC\/)?(?:wsl\.localhost|wsl\$)\/([^/]+)(\/.*)?$/i.exec(
        value,
      );
    if (share && share[1].toLowerCase() === distro.toLowerCase()) {
      if (share[2]?.startsWith("//")) throw new Error(ambiguous);
      return share[2] || "/";
    }
    const drive = /^(?:\/\/\?\/)?([a-z]):\/(.*)$/i.exec(value);
    if (!drive || drive[2].startsWith("/") || drive[2].includes(":"))
      throw new Error(ambiguous);
    const letter = drive[1].toUpperCase();
    if (!drives.includes(letter)) drives.push(letter);
    return { index: drives.indexOf(letter), suffix: drive[2] };
  });
  return {
    drives,
    paths(roots: string[]) {
      if (
        roots.length !== drives.length ||
        roots.some((root) => !root.startsWith("/"))
      )
        throw new Error("Cannot locate the dropped drive in WSL.");
      return parts.map((part) =>
        typeof part === "string"
          ? part
          : `${roots[part.index].replace(/\/$/, "")}/${part.suffix}`,
      );
    },
  };
}
