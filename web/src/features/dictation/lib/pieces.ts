export const RATE = 16_000;

/** When a recording may be cut. In seconds. */
export type Cut = {
  /** Shorter pieces give the recognizer too little to go by. */
  least: number;
  most: number;
  pause: number;
};

const BEFORE = 0.3;
/** A pause this long ends a piece of any length, and its silence is not kept. */
const SILENCE = 3;
/** Where the quietest moment is looked for when nobody pauses. */
const SEARCH = 10;

const seconds = (samples: number) => samples / RATE;

/** Loudness of one frame, 0 to 1. */
export function loudness(frame: Float32Array) {
  let sum = 0;
  for (const sample of frame) sum += sample * sample;
  return Math.sqrt(sum / (frame.length || 1));
}

/** Cuts speech at its pauses. Silence alone never becomes a piece. */
export function createPieces(
  cut: () => Cut,
  emit: (samples: Int16Array) => void,
) {
  let frames: Float32Array[] = [];
  let loud: number[] = [];
  let length = 0;
  let quiet = 0;
  let speech = false;
  let floor = 0.001;

  function take(count: number) {
    const taken = frames.splice(0, count);
    loud.splice(0, count);
    const size = taken.reduce((sum, frame) => sum + frame.length, 0);
    length -= size;
    return { taken, size };
  }

  function send(count: number) {
    const { taken, size } = take(count);
    const samples = new Int16Array(size);
    let at = 0;
    for (const frame of taken)
      for (const value of frame) {
        const sample = Math.max(-1, Math.min(1, value));
        samples[at++] = sample < 0 ? sample * 0x8000 : sample * 0x7fff;
      }
    emit(samples);
  }

  return {
    push(frame: Float32Array) {
      const level = loudness(frame);
      // Follows the noise of the room: down at once, up slowly.
      floor = Math.min(level < floor ? level : floor * 1.01, 0.02);
      const speaking = level > Math.max(0.003, floor * 3);
      frames.push(frame);
      loud.push(level);
      length += frame.length;
      quiet = speaking ? 0 : quiet + frame.length;
      if (speaking) speech = true;
      if (!speech) {
        while (seconds(length - frames[0].length) > BEFORE) take(1);
        return;
      }
      const { least, most, pause } = cut();
      if (
        seconds(quiet) >= SILENCE ||
        (seconds(quiet) >= pause && seconds(length) >= least)
      ) {
        send(frames.length);
        speech = false;
      } else if (seconds(length) >= most) {
        const recent = Math.max(
          1,
          loud.length - Math.ceil((SEARCH * RATE) / frame.length),
        );
        let at = recent;
        for (let index = recent; index < loud.length; index++)
          if (loud[index] < loud[at]) at = index;
        send(at);
      }
    },
    end() {
      if (speech) send(frames.length);
      take(frames.length);
      speech = false;
    },
  };
}

/** A WAV file in base64, which every voice service reads. */
export function wav(samples: Int16Array) {
  const size = samples.length * 2;
  const bytes = new Uint8Array(44 + size);
  const view = new DataView(bytes.buffer);
  const label = (at: number, text: string) => {
    for (let index = 0; index < text.length; index++)
      bytes[at + index] = text.charCodeAt(index);
  };
  label(0, "RIFF");
  view.setUint32(4, 36 + size, true);
  label(8, "WAVEfmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, RATE, true);
  view.setUint32(28, RATE * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  label(36, "data");
  view.setUint32(40, size, true);
  for (let index = 0; index < samples.length; index++)
    view.setInt16(44 + index * 2, samples[index], true);
  let text = "";
  for (let at = 0; at < bytes.length; at += 0x8000)
    text += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
  return btoa(text);
}
