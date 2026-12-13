"use strict";

// Phone side of the pairing and sealed-request protocol (Rust: mobile/pairing.rs).
// Loaded by the page and by the interop test harness, so it only touches WebCrypto.
(function (root) {
  const subtle = root.crypto.subtle;
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  const NONCE_LEN = 12;
  const TAG_LEN = 16;
  const DIR_REQUEST = 1;
  const PAIR_CONTEXT = "terax/pair/v1";
  const ID_PATTERN = /^[0-9a-f]{32}$/;

  function hex(bytes) {
    return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  }

  function unhex(text) {
    if (typeof text !== "string" || !/^(?:[0-9a-f]{2})+$/.test(text)) throw new Error("invalid hex");
    const out = new Uint8Array(text.length / 2);
    for (let i = 0; i < out.length; i += 1) out[i] = parseInt(text.slice(i * 2, i * 2 + 2), 16);
    return out;
  }

  function aesKey(raw) {
    return subtle.importKey("raw", raw, "AES-GCM", false, ["encrypt", "decrypt"]);
  }

  async function seal(key, nonce, context, plaintext) {
    const sealed = new Uint8Array(
      await subtle.encrypt({ name: "AES-GCM", iv: nonce, additionalData: encoder.encode(context) }, key, plaintext),
    );
    const out = new Uint8Array(NONCE_LEN + sealed.length);
    out.set(nonce);
    out.set(sealed, NONCE_LEN);
    return out;
  }

  async function open(key, context, body) {
    if (body.length < NONCE_LEN + TAG_LEN) throw new Error("sealed reply too short");
    return new Uint8Array(
      await subtle.decrypt(
        { name: "AES-GCM", iv: body.subarray(0, NONCE_LEN), additionalData: encoder.encode(context) },
        key,
        body.subarray(NONCE_LEN),
      ),
    );
  }

  function counterNonce(direction, counter) {
    const nonce = new Uint8Array(NONCE_LEN);
    nonce[3] = direction;
    new DataView(nonce.buffer).setBigUint64(4, BigInt(counter));
    return nonce;
  }

  // Sends our P-256 public key sealed with `authRaw`, which proves we hold it,
  // and derives the next key from the shared secret and the id Terax assigns.
  // A session handshake adds the device's handshake counter (8 bytes, big-endian)
  // after the key; Terax refuses one that is not above the last it accepted.
  async function handshake(authRaw, context, send, counter) {
    const pair = await subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, false, ["deriveBits"]);
    const publicKey = new Uint8Array(await subtle.exportKey("raw", pair.publicKey));
    let payload = publicKey;
    if (counter !== undefined) {
      if (!Number.isSafeInteger(counter) || counter < 1) throw new Error("invalid handshake counter");
      payload = new Uint8Array(publicKey.length + 8);
      payload.set(publicKey);
      new DataView(payload.buffer).setBigUint64(publicKey.length, BigInt(counter));
    }
    const authKey = await aesKey(authRaw);
    const nonce = root.crypto.getRandomValues(new Uint8Array(NONCE_LEN));
    const reply = JSON.parse(
      decoder.decode(
        await open(authKey, `${context}/res/${hex(publicKey)}`, await send(await seal(authKey, nonce, context, payload))),
      ),
    );
    const id = String(reply.id);
    if (!ID_PATTERN.test(id)) throw new Error("invalid id");
    const serverKey = await subtle.importKey("raw", unhex(reply.pub), { name: "ECDH", namedCurve: "P-256" }, false, []);
    const shared = await subtle.deriveBits({ name: "ECDH", public: serverKey }, pair.privateKey, 256);
    const hkdf = await subtle.importKey("raw", shared, "HKDF", false, ["deriveBits"]);
    const derived = await subtle.deriveBits(
      { name: "HKDF", hash: "SHA-256", salt: authRaw, info: encoder.encode(`${context}/${id}`) },
      hkdf,
      256,
    );
    return { id, secret: new Uint8Array(derived) };
  }

  function pair(pairingKey, send) {
    return handshake(pairingKey, PAIR_CONTEXT, send);
  }

  function openSession(deviceId, deviceSecret, counter, send) {
    return handshake(deviceSecret, `terax/session/v1/${deviceId}`, send, counter);
  }

  // Each request takes the next counter before any await, so concurrent
  // requests never share a nonce; each reply is bound to its request. A
  // counter can be reserved and sealed later (`reserve`, `sealAt`), so a request
  // the page may need in a hurry is sealed ahead; one never sent is skipped.
  async function session(id, secret) {
    const key = await aesKey(secret);
    const context = `terax/rpc/v1/${id}`;
    let sent = 0;
    async function sealAt(counter, message) {
      const body = await seal(key, counterNonce(DIR_REQUEST, counter), context, encoder.encode(JSON.stringify(message)));
      return { counter, body };
    }
    return {
      id,
      reserve() {
        sent += 1;
        return sent;
      },
      /** The highest counter taken so far. */
      last() {
        return sent;
      },
      sealAt,
      seal(message) {
        sent += 1;
        return sealAt(sent, message);
      },
      async open(counter, body) {
        return JSON.parse(decoder.decode(await open(key, `${context}/res/${counter}`, body)));
      },
    };
  }

  root.TeraxCrypto = Object.freeze({ hex, unhex, pair, openSession, session });
})(globalThis);
