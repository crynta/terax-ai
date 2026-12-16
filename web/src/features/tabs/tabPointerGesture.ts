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
