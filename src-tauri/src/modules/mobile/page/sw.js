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

self.addEventListener("push", (event) => {
  let alert = {};
  try {
    alert = event.data ? event.data.json() : {};
  } catch {}
  const title = typeof alert.title === "string" && alert.title ? alert.title : "Terax";
  const leaf = Number.isSafeInteger(alert.leaf) ? alert.leaf : null;
  const kind = alert.kind === "finished" ? "finished" : alert.kind === "alarm" ? "alarm" : "attention";
  // MenuTools' Wake-me-when-done alarm repeats every 20 s while it rings; each one re-alerts.
  const alarm = kind === "alarm";
  event.waitUntil(
    (async () => {
      // A fresh tag each time: replacing a tagged notification is silent on iOS, a new one rings.
      if (alarm) for (const old of await self.registration.getNotifications()) if (old.data?.view === "mac") old.close();
      await self.registration.showNotification(title, {
        body: typeof alert.body === "string" ? alert.body : "",
        icon: alarm ? "/icon-192.png" : agentIcon(alert.agent),
        // Android draws the status bar icon from this image's alpha only.
        badge: "/badge-96.png",
        tag: alarm ? `terax-alarm-${Date.now()}` : leaf === null ? `terax-${kind}` : `terax-${leaf}-${kind}`,
        renotify: kind !== "finished",
        requireInteraction: kind !== "finished",
        vibrate: alarm ? [300, 150, 300, 150, 600] : undefined,
        data: alarm ? { view: "mac" } : { leaf },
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
