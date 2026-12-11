import { getCurrentWebview, type DragDropEvent } from "@tauri-apps/api/webview";

type Subscriber = {
  receive(payload: DragDropEvent): void;
  failed(reason: unknown): void;
};

const subscribers = new Set<Subscriber>();
let listening = false;
let detach: (() => void) | undefined;

function stop() {
  const remove = detach;
  if (!remove || subscribers.size) return;
  detach = undefined;
  void Promise.resolve(remove())
    .catch(console.error)
    .finally(() => {
      listening = false;
      start();
    });
}

function start() {
  if (listening || !subscribers.size) return;
  listening = true;
  void getCurrentWebview()
    .onDragDropEvent(({ payload }) => {
      for (const listener of subscribers) listener.receive(payload);
    })
    .then(
      (remove) => {
        detach = remove;
        stop();
      },
      (reason: unknown) => {
        listening = false;
        const failed = [...subscribers];
        subscribers.clear();
        for (const listener of failed) listener.failed(reason);
      },
    );
}

export function listenWindowFileDrop(
  receive: Subscriber["receive"],
  failed: Subscriber["failed"],
) {
  const subscriber = { receive, failed };
  subscribers.add(subscriber);
  start();
  return () => {
    subscribers.delete(subscriber);
    stop();
  };
}
