"use strict";

// Runs page/crypto.js under Node's WebCrypto against the Rust side of the
// protocol (pairing.rs tests). Each exchange is one JSON line out and one in.
const fs = require("node:fs");
const path = require("node:path");
const readline = require("node:readline");
const vm = require("node:vm");

vm.runInThisContext(fs.readFileSync(path.join(__dirname, "page", "crypto.js"), "utf8"));
const { TeraxCrypto } = globalThis;
const lines = readline.createInterface({ input: process.stdin })[Symbol.asyncIterator]();

function say(message) {
  process.stdout.write(`${JSON.stringify(message)}\n`);
}

function exchange(step, id) {
  return async (body) => {
    say({ step, id, body: TeraxCrypto.hex(body) });
    const { value } = await lines.next();
    const reply = JSON.parse(value);
    if (reply.error) throw new Error(reply.error);
    return TeraxCrypto.unhex(reply.body);
  };
}

(async () => {
  const device = await TeraxCrypto.pair(TeraxCrypto.unhex(process.argv[2]), exchange("pair", null));
  const opened = await TeraxCrypto.openSession(device.id, device.secret, exchange("session", device.id));
  const session = await TeraxCrypto.session(opened.id, opened.secret);
  const { counter, body } = await session.seal({ m: "screen", p: { leaf: 7 } });
  const reply = await session.open(counter, await exchange("rpc", opened.id)(body));
  say({ done: reply });
  process.exit(0);
})().catch((error) => {
  say({ fail: String(error && error.stack ? error.stack : error) });
  process.exit(1);
});
