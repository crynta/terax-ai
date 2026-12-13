"use strict";
// Shows Terax's agent alerts while the page is closed. The push service only relays ciphertext;
// the browser decrypts it for this worker. A tap opens the page on that terminal.

// Agents with their own notification icon (`/agent-<name>.png`); others get the generic mark.
const AGENT_ICONS = ["claude", "codex", "antigravity", "gemini", "opencode", "grok", "qwen", "copilot", "kimi", "pi", "cursor", "agent"];

function agentIcon(agent) {
  if (typeof agent !== "string" || !agent) return "/icon-192.png";
  return `/agent-${AGENT_ICONS.includes(agent) ? agent : "agent"}.png`;
}

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => event.waitUntil(self.clients.claim()));

// Counts notifications shown by this worker, so two in the same millisecond get distinct tags.
let shown = 0;

self.addEventListener("push", (event) => {
  let alert = {};
  try {
    alert = event.data ? event.data.json() : {};
  } catch {}
  const title = typeof alert.title === "string" && alert.title ? alert.title : "Terax";
  const leaf = Number.isSafeInteger(alert.leaf) ? alert.leaf : null;
  // "unpaired": Terax dropped this phone after a day without the page; the tap opens it to pair again.
  const kind = ["finished", "alarm", "unpaired"].includes(alert.kind) ? alert.kind : "attention";
  // MenuTools' Wake-me-when-done alarm repeats every 20 s while it rings; each one re-alerts.
  const alarm = kind === "alarm";
  // One notification per terminal and kind stays in the tray: the newest.
  const slot = alarm ? "alarm" : leaf === null ? kind : `${leaf}-${kind}`;
  event.waitUntil(
    (async () => {
      // A fresh tag each time: replacing a tagged notification is silent on iOS, a new one rings.
      // The one it supersedes is closed instead.
      for (const old of await self.registration.getNotifications()) {
        // Tags without a time are from the worker before it.
        if (old.data?.slot === slot || old.tag === `terax-${slot}` || (alarm && old.data?.view === "mac")) old.close();
      }
      shown += 1;
      await self.registration.showNotification(title, {
        body: typeof alert.body === "string" ? alert.body : "",
        icon: alarm || kind === "unpaired" ? "/icon-192.png" : agentIcon(alert.agent),
        // Android draws the status bar icon from this image's alpha only.
        badge: "/badge-96.png",
        tag: `terax-${slot}-${Date.now()}-${shown}`,
        renotify: true,
        requireInteraction: kind !== "finished",
        vibrate: alarm ? [300, 150, 300, 150, 600] : undefined,
        data: alarm ? { view: "mac", slot } : { leaf, slot },
      });
    })(),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const leaf = event.notification.data?.leaf;
  const view = event.notification.data?.view === "mac" ? "mac" : null;
  const target = view ? "/#view=mac" : Number.isSafeInteger(leaf) ? `/#leaf=${leaf}` : "/";
  event.waitUntil(
    (async () => {
      const pages = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
      const page = pages.find((client) => new URL(client.url).origin === self.location.origin);
      if (page) {
        if (view) page.postMessage({ type: "open-view", view });
        else if (Number.isSafeInteger(leaf)) page.postMessage({ type: "open-leaf", leaf });
        await page.focus();
        return;
      }
      await self.clients.openWindow(target);
    })(),
  );
});
