import { loadTerminalBench } from "@/features/terminal";
import { onSettled } from "solid-js";
import { createBenchApp } from "./app";
import { startBenchDriver } from "./driver";

export default function BenchBridge(
  props: Parameters<typeof createBenchApp>[0],
) {
  onSettled(() => {
    let active = true;
    void loadTerminalBench().then((terminal) => {
      if (active) return startBenchDriver(createBenchApp(props, terminal));
    });
    return () => {
      active = false;
    };
  });
  return null;
}
