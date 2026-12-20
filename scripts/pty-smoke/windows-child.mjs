import { once } from "node:events";
import { stdin, stdout } from "node:process";
import { setImmediate, setTimeout } from "node:timers/promises";

const leaf = process.argv[2];
if (!stdin.isTTY || !stdout.isTTY || !/^(?:[1-9]|[12]\d|3[01])$/.test(leaf)) {
  process.exit(2);
}

const prefix = `~TX1:${leaf.padStart(2, "0")}:`;
const frame = (value) => `${prefix}${value}~\r\n`;
const alphabet = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const pattern = alphabet.repeat(2);

async function send(data) {
  if (!stdout.write(data)) await once(stdout, "drain");
}

async function stream(kind) {
  const flood = kind === "F";
  const batch = flood ? 16 : 1;
  const count = flood ? 65_536 : 50;
  for (let i = 0; i < count; i += batch) {
    let output = "";
    for (let j = i; j < i + batch; j++) {
      const start = j % alphabet.length;
      const seq = String(j).padStart(6, "0");
      output += frame(`${kind}:${seq}:${pattern.slice(start, start + 46)}`);
    }
    await send(output);
    if (flood) await setImmediate();
    else await setTimeout(20);
  }
  await send(frame(`END:${kind}`));
}

async function run() {
  let command = "";
  let remaining = 80;
  let sizes = 0;
  let streamed = false;
  stdin.setRawMode(true);
  await send(frame("READY"));
  for await (const input of stdin) {
    for (const byte of input) {
      if (byte !== 13) {
        if (byte < 32 || byte > 126 || command.length >= 4) return 2;
        command += String.fromCharCode(byte);
        continue;
      }
      if (--remaining < 0) return 2;
      if (/^e\d{3}$/.test(command)) {
        await send(frame(`E:${command.slice(1)}`));
      } else if (command === "z") {
        await send(frame(`Z:${sizes++}:${stdout.getWindowSize().join("x")}`));
      } else if (!streamed && (command === "s" || command === "f")) {
        streamed = true;
        await stream(command.toUpperCase());
      } else if (command === "q") {
        await send(frame("BYE"));
        return 3;
      } else {
        return 2;
      }
      command = "";
    }
  }
  return 2;
}

process.exitCode = await run().catch(() => 2);
