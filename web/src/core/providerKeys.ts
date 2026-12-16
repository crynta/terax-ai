const channelName = "terax-provider-keys";

function openChannel(): BroadcastChannel | undefined {
  if (typeof BroadcastChannel === "undefined") return;
  try {
    return new BroadcastChannel(channelName);
  } catch (error) {
    console.error(error);
  }
}

export function notifyProviderKeysChanged() {
  const channel = openChannel();
  if (!channel) return;
  try {
    channel.postMessage(null);
  } catch (error) {
    console.error(error);
  } finally {
    channel.close();
  }
}

export function listenProviderKeysChanged(refresh: () => void) {
  const channel = openChannel();
  if (!channel) {
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }
  channel.onmessage = refresh;
  return () => channel.close();
}
