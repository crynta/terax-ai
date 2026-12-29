const TAB_DRAG_THRESHOLD_PX = 8;

export type TabPointerGesture = {
  pointerId: number;
  startX: number;
  fromId: number;
  active: boolean;
};

export function tabDragStarted(gesture: TabPointerGesture, clientX: number) {
  return (
    gesture.active ||
    Math.abs(clientX - gesture.startX) >= TAB_DRAG_THRESHOLD_PX
  );
}

export function finishTabPointerGesture(
  gesture: TabPointerGesture | null,
  pointerId: number,
  button: number,
) {
  if (!gesture || gesture.pointerId !== pointerId || button !== 0) return null;
  return { tabId: gesture.fromId, reorder: gesture.active };
}

export type DropEdge = "left" | "right" | "up" | "down";

// The outer quarter of a card splits it. Its center joins the tabs.
export function dropEdge(
  { left, top, width, height }: DOMRect,
  x: number,
  y: number,
): DropEdge | undefined {
  const across = (x - left) / width;
  const along = (y - top) / height;
  const edges: [DropEdge, number][] = [
    ["left", across],
    ["right", 1 - across],
    ["up", along],
    ["down", 1 - along],
  ];
  const [edge, distance] = edges.reduce((a, b) => (b[1] < a[1] ? b : a));
  return distance < 0.25 ? edge : undefined;
}
