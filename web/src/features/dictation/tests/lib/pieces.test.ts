import { expect, it } from "vitest";
import { type Cut, createPieces, RATE, wav } from "../../lib/pieces";

const FRAME = RATE / 20;
const CUT: Cut = { least: 20, most: 60, pause: 0.7 };

function setup(cut = CUT) {
  const pieces: number[] = [];
  const cutter = createPieces(
    () => cut,
    (samples) => pieces.push(samples.length / RATE),
  );
  const play = (seconds: number, level: number) => {
    for (let at = 0; at < Math.round(seconds * 20); at++)
      cutter.push(new Float32Array(FRAME).fill(level));
  };
  return { cutter, pieces, play };
}

it("cuts at a pause once there is enough to go by", () => {
  const { cutter, pieces, play } = setup();
  play(10, 0.1);
  play(1, 0);
  play(10, 0.1);
  expect(pieces).toEqual([]);
  play(1, 0);
  expect(pieces).toHaveLength(1);
  expect(pieces[0]).toBeCloseTo(21.7, 1);
  play(2, 0.1);
  cutter.end();
  expect(pieces).toHaveLength(2);
});

it("cuts without a pause at the quietest moment, and loses nothing", () => {
  const { cutter, pieces, play } = setup();
  play(55, 0.1);
  play(0.2, 0.05);
  play(35, 0.1);
  cutter.end();
  expect(pieces).toHaveLength(2);
  expect(pieces[0]).toBeCloseTo(55, 0);
  expect(pieces[0] + pieces[1]).toBeCloseTo(90.2, 5);
});

it("never sends silence, however long it is", () => {
  const { cutter, pieces, play } = setup();
  play(600, 0.0005);
  cutter.end();
  expect(pieces).toEqual([]);
  play(2, 0.1);
  play(300, 0.0005);
  cutter.end();
  expect(pieces).toHaveLength(1);
  expect(pieces[0]).toBeLessThan(6);
});

it("keeps ten minutes of speech in pieces that every service takes", () => {
  const { cutter, pieces, play } = setup();
  for (let at = 0; at < 60; at++) {
    play(9, 0.1);
    play(1, 0);
  }
  cutter.end();
  expect(Math.max(...pieces) * RATE * 2).toBeLessThan(8 * 1024 * 1024);
  expect(pieces.reduce((sum, length) => sum + length)).toBeGreaterThan(580);
});

it("makes the WAV file the reader on this Mac expects", () => {
  const bytes = Uint8Array.from(atob(wav(new Int16Array([1, -1]))), (c) =>
    c.charCodeAt(0),
  );
  expect(new TextDecoder().decode(bytes.slice(0, 4))).toBe("RIFF");
  expect([...bytes.slice(20, 24)]).toEqual([1, 0, 1, 0]);
  expect(new DataView(bytes.buffer).getUint32(24, true)).toBe(16_000);
  expect([...bytes.slice(34, 36)]).toEqual([16, 0]);
  expect([...bytes.slice(44)]).toEqual([1, 0, 255, 255]);
});
