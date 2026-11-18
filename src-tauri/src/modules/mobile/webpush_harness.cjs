"use strict";

// Independent RFC 8291 decryptor on Node's crypto for the webpush.rs tests.
// It checks itself against the RFC's example message, prints a receiver key
// and auth secret, then decrypts each body Rust sends. One JSON line each way.
const crypto = require("node:crypto");
const readline = require("node:readline");

const b64 = (bytes) => Buffer.from(bytes).toString("base64url");
const unb64 = (text) => Buffer.from(text.replace(/\s+/g, ""), "base64url");

function say(message) {
  process.stdout.write(`${JSON.stringify(message)}\n`);
}

function hkdf(ikm, salt, info, length) {
  return Buffer.from(crypto.hkdfSync("sha256", ikm, salt, info, length));
}

function decrypt(body, receiver, auth) {
  if (body.length < 21) throw new Error("body shorter than the header");
  const salt = body.subarray(0, 16);
  const recordSize = body.readUInt32BE(16);
  const idLength = body[20];
  const senderPublic = body.subarray(21, 21 + idLength);
  const record = body.subarray(21 + idLength);
  if (recordSize !== 4096) throw new Error(`record size ${recordSize}`);
  if (idLength !== 65 || senderPublic[0] !== 0x04) throw new Error("keyid is not a P-256 point");
  if (record.length > recordSize || record.length < 17) throw new Error("record length");

  const secret = receiver.computeSecret(senderPublic);
  const keyInfo = Buffer.concat([Buffer.from("WebPush: info\0"), receiver.getPublicKey(), senderPublic]);
  const ikm = hkdf(secret, auth, keyInfo, 32);
  const cek = hkdf(ikm, salt, Buffer.from("Content-Encoding: aes128gcm\0"), 16);
  const nonce = hkdf(ikm, salt, Buffer.from("Content-Encoding: nonce\0"), 12);

  const decipher = crypto.createDecipheriv("aes-128-gcm", cek, nonce);
  decipher.setAuthTag(record.subarray(record.length - 16));
  const padded = Buffer.concat([decipher.update(record.subarray(0, record.length - 16)), decipher.final()]);
  let end = padded.length - 1;
  while (end >= 0 && padded[end] === 0) end -= 1;
  if (end < 0 || padded[end] !== 0x02) throw new Error("missing last-record delimiter");
  return padded.subarray(0, end);
}

function selfCheck() {
  const receiver = crypto.createECDH("prime256v1");
  receiver.setPrivateKey(unb64("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94"));
  const expectedPublic = unb64(
    "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
  );
  if (!receiver.getPublicKey().equals(expectedPublic)) throw new Error("RFC receiver key mismatch");
  const message = unb64(`
    DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml
    mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT
    pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN`);
  const plain = decrypt(message, receiver, unb64("BTBZMqHH6r4Tts7J_aSIgg")).toString("utf8");
  if (plain !== "When I grow up, I want to be a watermelon") {
    throw new Error(`RFC vector decrypted to ${JSON.stringify(plain)}`);
  }
}

(async () => {
  selfCheck();
  say({ rfc: "ok" });

  const receiver = crypto.createECDH("prime256v1");
  receiver.generateKeys();
  const auth = crypto.randomBytes(16);
  say({ p256dh: b64(receiver.getPublicKey()), auth: b64(auth) });

  for await (const line of readline.createInterface({ input: process.stdin })) {
    const { body } = JSON.parse(line);
    say({ plain: b64(decrypt(unb64(body), receiver, auth)) });
  }
  process.exit(0);
})().catch((error) => {
  say({ fail: String(error && error.stack ? error.stack : error) });
  process.exit(1);
});
