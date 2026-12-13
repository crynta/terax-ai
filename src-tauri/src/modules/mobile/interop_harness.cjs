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

async function refused(promise) {
  try {
    await promise;
  } catch {
    return true;
  }
  return false;
}

(async () => {
  const device = await TeraxCrypto.pair(TeraxCrypto.unhex(process.argv[2]), exchange("pair", null));
  let first = null;
  const opened = await TeraxCrypto.openSession(device.id, device.secret, 5, (body) => {
    first = body;
    return exchange("session", device.id)(body);
  });
  const session = await TeraxCrypto.session(opened.id, opened.secret);
  const { counter, body } = await session.seal({ m: "screen", p: { leaf: 7 } });
  const reply = await session.open(counter, await exchange("rpc", opened.id)(body));
  // A captured handshake sent again, and a fresh one with a counter already used, are refused.
  if (!(await refused(exchange("replay", device.id)(first)))) throw new Error("replayed handshake accepted");
  if (!(await refused(TeraxCrypto.openSession(device.id, device.secret, 5, exchange("stale", device.id))))) {
    throw new Error("stale counter accepted");
  }
  const next = await TeraxCrypto.openSession(device.id, device.secret, 6, exchange("session", device.id));
  say({ done: { ...reply, reopened: /^[0-9a-f]{32}$/.test(next.id) } });
  process.exit(0);
})().catch((error) => {
  say({ fail: String(error && error.stack ? error.stack : error) });
  process.exit(1);
});
