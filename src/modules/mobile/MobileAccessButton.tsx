import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { cn } from "@/lib/utils";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { SmartPhone01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { lazy, Suspense, useEffect, useState } from "react";
import {
  alertWarning,
  MOBILE_OFF,
  MOBILE_STATUS_EVENT,
  type MobileStatus,
} from "./lib/status";

const MobileAccessPanel = lazy(() => import("./MobileAccessPanel"));

export function MobileAccessButton() {
  const [open, setOpen] = useState(false);
  const [status, setStatus] = useState<MobileStatus>(MOBILE_OFF);
  const shareMac = usePreferencesStore((s) => s.mobileShareMac);
  const hydrated = usePreferencesStore((s) => s.hydrated);

  // The native side refuses MenuTools requests on its own, so the choice holds
  // whether or not this panel was ever opened. It refuses them until told, so
  // nothing is sent before the stored choice has loaded.
  useEffect(() => {
    if (!hydrated) return;
    void invoke("mobile_set_mac_sharing", { shared: shareMac }).catch(() => {});
  }, [shareMac, hydrated]);

  useEffect(() => {
    let disposed = false;
    let heard = false;
    let unlisten: (() => void) | undefined;
    void listen<MobileStatus>(MOBILE_STATUS_EVENT, ({ payload }) => {
      heard = true;
      setStatus(payload);
    }).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    // After a reload the server and tunnel may still run; no event says so.
    void invoke<MobileStatus>("mobile_status")
      .then((current) => {
        if (!disposed && !heard) setStatus(current);
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const live = status.running && status.tunnel.state === "ready";
  const warning = alertWarning(status);
  const label = warning ?? (live ? "Phone access is on" : "Phone access");

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          size="icon-sm"
          variant="ghost"
          title={label}
          aria-label={label}
          className={cn(
            "relative shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground",
            status.running && "text-foreground",
          )}
        >
          <HugeiconsIcon icon={SmartPhone01Icon} size={16} strokeWidth={1.75} />
          {status.running && (
            <span
              className={cn(
                "absolute top-1 right-1 size-1.5 rounded-full",
                live && !warning ? "bg-emerald-500" : "bg-amber-500",
              )}
            />
          )}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-80 gap-3">
        {open && (
          <Suspense fallback={<div className="h-40" />}>
            <MobileAccessPanel status={status} onStatus={setStatus} />
          </Suspense>
        )}
      </PopoverContent>
    </Popover>
  );
}
