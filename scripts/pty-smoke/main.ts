import { driver } from "@smoke-driver";
import { run } from "@smoke-scenarios";
import { finish } from "./scenarios";

declare const __SMOKE_WINDOWS__: boolean;

const saved = sessionStorage.getItem("pty-smoke");
if (saved) sessionStorage.removeItem("pty-smoke");

run(driver, saved ? JSON.parse(saved) : null).then(
  (result) => finish(driver, result),
  (error) =>
    finish(
      driver,
      __SMOKE_WINDOWS__
        ? { error: "Windows PTY scenario failed" }
        : { error: String(error), stack: (error as Error).stack },
    ),
);
