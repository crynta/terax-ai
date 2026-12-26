// A visible webview can keep delivering PTY updates and timers while its
// animation callback is held until the next interaction. Bound that wait
// once per scheduled draw, never once per pane or PTY notification.
const FRAME_TIMEOUT_MS = 250;

export function requestTerminalFrame(draw: FrameRequestCallback): () => void {
  let pending = true;
  const frame = requestAnimationFrame((at) => {
    if (!pending) return;
    pending = false;
    clearTimeout(deadline);
    draw(at);
  });
  const deadline = setTimeout(() => {
    if (!pending) return;
    cancel();
    draw(performance.now());
  }, FRAME_TIMEOUT_MS);

  function cancel() {
    if (!pending) return;
    pending = false;
    cancelAnimationFrame(frame);
    clearTimeout(deadline);
  }
  return cancel;
}
