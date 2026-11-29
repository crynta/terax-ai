import type { JSX } from "@solidjs/web";
import { createSignal } from "solid-js";

export type ToastId = number | string;
type ToastContent = JSX.Element | (() => JSX.Element);

interface ToastAction {
  label: JSX.Element;
  onClick?: (event: MouseEvent) => void;
}

export interface ToastOptions {
  id?: ToastId;
  description?: ToastContent;
  icon?: JSX.Element;
  duration?: number;
  action?: ToastAction;
  cancel?: ToastAction;
  onDismiss?: (toast: ToastNotification) => void;
  onAutoClose?: (toast: ToastNotification) => void;
}

export interface ToastNotification extends ToastOptions {
  id: ToastId;
  title: ToastContent;
  type: "default" | "success" | "info" | "warning" | "error";
}

interface ToastEntry {
  notification: ToastNotification;
  closing: boolean;
}

export const TOAST_EXIT_MS = 200;
let nextId = 1;
let entries: ToastEntry[] = [];
const [toastEntries, setToastEntries] = createSignal<readonly ToastEntry[]>([]);

export { toastEntries };

function publish(next: ToastEntry[]) {
  entries = next;
  setToastEntries(next);
}

function add(
  type: ToastNotification["type"],
  title: ToastContent,
  options?: ToastOptions,
) {
  let id = options?.id;
  if (id === undefined) {
    do {
      id = nextId++;
    } while (entries.some((entry) => entry.notification.id === id));
  }
  const existing = entries.find((entry) => entry.notification.id === id);
  const notification = {
    ...(!existing?.closing ? existing?.notification : undefined),
    ...options,
    title,
    type,
    id,
  };
  const entry = { notification, closing: false };
  publish(
    existing && !existing.closing
      ? entries.map((candidate) => (candidate === existing ? entry : candidate))
      : [entry, ...entries.filter((candidate) => candidate !== existing)],
  );
  return id;
}

export function closeToast(
  notification: ToastNotification,
  reason: "dismiss" | "expire" | "action",
) {
  // An old timer or action can still be running after an update of the same id.
  const entry = entries.find(
    (candidate) => candidate.notification === notification,
  );
  if (!entry || entry.closing) return;
  const closing = { notification, closing: true };
  publish(
    entries.map((candidate) => (candidate === entry ? closing : candidate)),
  );
  setTimeout(() => {
    if (entries.includes(closing)) {
      publish(entries.filter((candidate) => candidate !== closing));
    }
  }, TOAST_EXIT_MS);

  if (reason === "dismiss") notification.onDismiss?.(notification);
  if (reason === "expire") notification.onAutoClose?.(notification);
}

function dismiss(id?: ToastId) {
  for (const { notification, closing } of entries) {
    if (!closing && (id === undefined || id === notification.id)) {
      closeToast(notification, "dismiss");
    }
  }
  return id;
}

function notifier(type: ToastNotification["type"]) {
  return (title: ToastContent, options?: ToastOptions) =>
    add(type, title, options);
}

export const toast = Object.assign(notifier("default"), {
  message: notifier("default"),
  success: notifier("success"),
  info: notifier("info"),
  warning: notifier("warning"),
  error: notifier("error"),
  dismiss,
});
