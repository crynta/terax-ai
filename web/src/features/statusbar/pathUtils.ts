export type Segment = {
  label: string;
  fullPath: string;
  isHome: boolean;
};

const WINDOWS_DRIVE = /^([A-Za-z]:)(.*)$/;

function normalize(p: string): string {
  return p.replace(/\\/g, "/");
}

function underRoot(path: string, root: string): boolean {
  if (path.length < root.length) return false;
  if (!root) return false;
  if (
    path.length !== root.length &&
    !root.endsWith("/") &&
    path[root.length] !== "/"
  )
    return false;
  const prefix = path.slice(0, root.length);
  if (prefix === root) return true;
  if (/^[A-Za-z]:(?:\/|$)/.test(root))
    return prefix.toLowerCase() === root.toLowerCase();
  const share = /^\/\/[^/]+\/[^/]+/.exec(root)?.[0];
  if (!share) return false;
  return (
    prefix.slice(0, share.length).toLowerCase() === share.toLowerCase() &&
    prefix.slice(share.length) === root.slice(share.length)
  );
}

export function segmentsFromCwd(cwd: string, home: string | null): Segment[] {
  const normCwd = normalize(cwd);
  const normHome =
    home !== null ? normalize(home).replace(/([^/:])\/+$/, "$1") : null;

  const usingHome = normHome !== null && underRoot(normCwd, normHome);

  let rootSegment: Segment;
  let tail: string;

  if (usingHome) {
    rootSegment = {
      label: "~",
      fullPath: normCwd.slice(0, normHome.length),
      isHome: true,
    };
    tail = normCwd.slice(normHome.length).replace(/^\//, "");
  } else {
    const driveMatch = WINDOWS_DRIVE.exec(normCwd);
    if (driveMatch) {
      const drive = driveMatch[1];
      rootSegment = { label: drive, fullPath: `${drive}/`, isHome: false };
      tail = driveMatch[2].replace(/^\//, "");
    } else {
      rootSegment = { label: "/", fullPath: "/", isHome: false };
      tail = normCwd.replace(/^\//, "");
    }
  }

  const parts = tail === "" ? [] : tail.split("/").filter(Boolean);
  const segments: Segment[] = [rootSegment];

  let acc = rootSegment.fullPath;
  for (const part of parts) {
    acc = acc.endsWith("/") ? acc + part : `${acc}/${part}`;
    segments.push({ label: part, fullPath: acc, isHome: false });
  }
  return segments;
}
