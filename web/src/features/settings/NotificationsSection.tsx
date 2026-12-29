import { commands } from "@/core/commands";
import { IS_MAC } from "@/core/platform";
import { displayAgent, type OsNotificationResult } from "@/features/agents";
import { Button } from "@/ui/button";
import { createSignal, onSettled } from "solid-js";
import { SectionHeader, SettingGroup, SettingRow, useSettings } from "./form";
import { useNavigate } from "./navigation";
import { ToggleRow } from "./preferences/controls";

const SOURCES = ["claude", "codex", "gemini", "pi"] as const;

type TestState = OsNotificationResult | "idle" | "waiting" | "sending";

const testText: Record<TestState, string> = {
  idle: "Comes in two seconds. Switch to another app.",
  waiting: "Switch to another app now.",
  sending: "Sending.",
  requested: "Sent. If nothing appeared, a Focus mode may be hiding it.",
  denied: IS_MAC
    ? "The system blocks Terax. Allow it in System Settings, Notifications, Terax."
    : "The system blocks Terax. Allow it in the notification settings of your system.",
  failed: "The system did not take the notification.",
};

export function NotificationsSection() {
  const settings = useSettings();
  const navigate = useNavigate();
  const [test, setTest] = createSignal<TestState>("idle");
  const [sources, setSources] = createSignal<readonly string[]>();
  const enabled = () => settings.prefs.agentNotifications;
  const pending = () => test() === "waiting" || test() === "sending";
  onSettled(() => {
    let active = true;
    void Promise.all(
      SOURCES.map((agent) =>
        commands.agentHooksStatus(agent).catch(() => false),
      ),
    ).then((on) => {
      if (active) setSources(SOURCES.filter((_, index) => on[index]));
    });
    return () => {
      active = false;
    };
  });
  const run = async () => {
    const sound = settings.prefs.agentNotificationSound;
    setTest("waiting");
    await new Promise((resolve) => setTimeout(resolve, 2000));
    setTest("sending");
    try {
      const { testAgentOsNotification } = await import(
        "@/features/agents/lib/notify"
      );
      setTest(await testAgentOsNotification(sound));
    } catch {
      setTest("failed");
    }
  };
  const who = () => {
    const list = sources();
    if (!list) return "Checking.";
    return list.length
      ? list.map(displayAgent).join(", ")
      : "No agent is connected yet, so nothing can alert you.";
  };
  const broken = () => test() === "denied" || test() === "failed";

  return (
    <div class="flex flex-col gap-6">
      <SectionHeader title="Notifications" />
      <SettingGroup>
        <ToggleRow field="agentNotifications" />
        <ToggleRow field="agentNotificationSound" disabled={!enabled()} />
        <SettingRow
          setting="notifications.test"
          description={broken() ? "" : testText[test()]}
          error={broken() ? testText[test()] : undefined}
        >
          <Button
            variant="outline"
            size="sm"
            disabled={!enabled() || pending()}
            onClick={() => void run()}
          >
            Send a test
          </Button>
        </SettingRow>
        <SettingRow setting="notifications.agents" description={who()}>
          <Button
            variant="outline"
            size="sm"
            onClick={() => navigate("agents")}
          >
            Open Agents
          </Button>
        </SettingRow>
      </SettingGroup>
    </div>
  );
}
