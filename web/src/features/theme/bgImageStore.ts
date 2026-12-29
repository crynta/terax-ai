const DB_NAME = "terax-bg-images";
const STORE = "images";
const VERSION = 1;

let dbPromise: Promise<IDBDatabase> | null = null;

function openDb(): Promise<IDBDatabase> {
  if (dbPromise) return dbPromise;
  const p = new Promise<IDBDatabase>((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, VERSION);
    req.onupgradeneeded = () => {
      req.result.createObjectStore(STORE);
    };
    req.onsuccess = () => {
      const db = req.result;
      // A blocked request can still succeed after we have rejected it.
      if (dbPromise !== p) {
        db.close();
        return;
      }
      const forget = () => {
        if (dbPromise === p) dbPromise = null;
      };
      db.onclose = forget;
      db.onversionchange = () => {
        forget();
        db.close();
      };
      resolve(db);
    };
    req.onerror = () => reject(req.error);
    req.onblocked = () => reject(new Error("IndexedDB blocked by another tab"));
  }).catch((e) => {
    if (dbPromise === p) dbPromise = null;
    throw e;
  });
  dbPromise = p;
  return p;
}

// An individual request can succeed before the commit fails. The transaction
// error is available at abort, which can also happen without a request error.
function waitForWrite(
  tx: IDBTransaction,
  action: "save" | "remove",
): Promise<void> {
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onabort = () =>
      reject(
        tx.error ??
          new DOMException(
            `Could not ${action} the background image. Try again.`,
            "AbortError",
          ),
      );
  });
}

async function putBgImage(id: string, blob: Blob): Promise<void> {
  const db = await openDb();
  try {
    const tx = db.transaction(STORE, "readwrite");
    tx.objectStore(STORE).put(blob, id);
    await waitForWrite(tx, "save");
  } catch (e) {
    if (e instanceof DOMException && e.name === "QuotaExceededError") {
      throw new Error(
        "Not enough storage to save this image. Remove unused themes or backgrounds and try again.",
      );
    }
    throw e;
  }
}

export async function getBgImage(id: string): Promise<Blob | null> {
  const db = await openDb();
  return new Promise<Blob | null>((resolve, reject) => {
    const tx = db.transaction(STORE, "readonly");
    const req = tx.objectStore(STORE).get(id);
    req.onsuccess = () => resolve((req.result as Blob | undefined) ?? null);
    req.onerror = () => reject(req.error);
  });
}

export async function deleteBgImage(id: string): Promise<void> {
  const db = await openDb();
  const tx = db.transaction(STORE, "readwrite");
  tx.objectStore(STORE).delete(id);
  await waitForWrite(tx, "remove");
}

const MAX_DIM = 2560;
const JPEG_QUALITY = 0.88;
const MAX_STATIC_BYTES = 30 * 1024 * 1024;
const MAX_ANIMATED_BYTES = 10 * 1024 * 1024;
const WEBP_SNIFF_BYTES = 64;
const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${Math.round(n / 1024)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

async function isAnimatedPng(blob: Blob): Promise<boolean> {
  const blockSize = 4096;
  let start = 0;
  let view = new DataView(await blob.slice(0, blockSize).arrayBuffer());
  if (
    view.byteLength < PNG_SIGNATURE.length ||
    PNG_SIGNATURE.some((byte, i) => view.getUint8(i) !== byte)
  )
    return false;
  let offset = PNG_SIGNATURE.length;
  while (offset + 12 <= blob.size) {
    if (offset + 8 > start + view.byteLength) {
      start = offset;
      view = new DataView(
        await blob.slice(start, start + blockSize).arrayBuffer(),
      );
    }
    const index = offset - start;
    const length = view.getUint32(index);
    const end = offset + length + 12;
    if (end > blob.size) return false;
    const type = String.fromCharCode(
      ...new Uint8Array(view.buffer, index + 4, 4),
    );
    if (type === "acTL") return length === 8;
    if (type === "IDAT" || type === "IEND") return false;
    offset = end;
  }
  return false;
}

async function isAnimated(blob: Blob): Promise<boolean> {
  const t = blob.type.toLowerCase();
  if (t === "image/gif" || t === "image/apng") return true;
  if (t === "image/png" && blob.size <= MAX_STATIC_BYTES)
    return isAnimatedPng(blob);
  if (t !== "image/webp") return false;
  const head = new Uint8Array(
    await blob.slice(0, WEBP_SNIFF_BYTES).arrayBuffer(),
  );
  if (
    head.length < 30 ||
    head[0] !== 0x52 ||
    head[1] !== 0x49 ||
    head[2] !== 0x46 ||
    head[3] !== 0x46 ||
    head[8] !== 0x57 ||
    head[9] !== 0x45 ||
    head[10] !== 0x42 ||
    head[11] !== 0x50
  )
    return false;
  if (
    head[12] === 0x56 &&
    head[13] === 0x50 &&
    head[14] === 0x38 &&
    head[15] === 0x58
  ) {
    return (head[20] & 0x02) !== 0;
  }
  return false;
}

export async function importBgImageFromFile(
  file: File,
): Promise<{ id: string; blob: Blob }> {
  if (!file.type.startsWith("image/")) {
    throw new Error("This file isn't an image.");
  }
  const id = crypto.randomUUID();
  const animated = await isAnimated(file);
  const limit = animated ? MAX_ANIMATED_BYTES : MAX_STATIC_BYTES;
  if (file.size > limit) {
    const limitMb = Math.round(limit / 1024 / 1024);
    throw new Error(
      animated
        ? `Animated images are limited to ${limitMb} MB to keep things smooth. This one is ${formatBytes(file.size)}.`
        : `Images are limited to ${limitMb} MB. This one is ${formatBytes(file.size)}.`,
    );
  }
  if (animated) {
    const type = file.type.toLowerCase();
    const png = type === "image/png" || type === "image/apng";
    if (png) (await decodeImage(file)).close();
    const blob = file.slice(0, file.size, png ? "image/apng" : file.type);
    await putBgImage(id, blob);
    return { id, blob };
  }
  const bitmap = await decodeImage(file);
  const { width, height } = bitmap;
  const scale = Math.min(1, MAX_DIM / Math.max(width, height));
  const targetW = Math.max(1, Math.round(width * scale));
  const targetH = Math.max(1, Math.round(height * scale));
  try {
    const blob = await encodeJpeg(bitmap, targetW, targetH);
    await putBgImage(id, blob);
    return { id, blob };
  } finally {
    bitmap.close();
  }
}

async function decodeImage(file: Blob): Promise<ImageBitmap> {
  try {
    return await createImageBitmap(file);
  } catch {
    throw new Error("This image couldn't be decoded. Try a different file.");
  }
}

async function encodeJpeg(
  bitmap: ImageBitmap,
  w: number,
  h: number,
): Promise<Blob> {
  if (typeof OffscreenCanvas !== "undefined") {
    const off = new OffscreenCanvas(w, h);
    const ctx = off.getContext("2d");
    if (!ctx) throw new Error("offscreen 2D context unavailable");
    ctx.drawImage(bitmap, 0, 0, w, h);
    return off.convertToBlob({ type: "image/jpeg", quality: JPEG_QUALITY });
  }
  const canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("canvas 2D context unavailable");
  ctx.drawImage(bitmap, 0, 0, w, h);
  try {
    return await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob(
        (b) => (b ? resolve(b) : reject(new Error("failed to encode image"))),
        "image/jpeg",
        JPEG_QUALITY,
      );
    });
  } finally {
    canvas.width = 0;
    canvas.height = 0;
  }
}
