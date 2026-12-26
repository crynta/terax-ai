// Runs in the audio thread. Sends what the microphone hears in short frames.
const SIZE = 800;

registerProcessor(
  "terax-microphone",
  class extends AudioWorkletProcessor {
    frame = new Float32Array(SIZE);
    filled = 0;
    over = false;

    constructor() {
      super();
      this.port.onmessage = () => {
        this.port.postMessage(this.frame.slice(0, this.filled));
        this.port.postMessage(null);
        this.over = true;
      };
    }

    process([input]) {
      const samples = input[0];
      if (!samples || this.over) return !this.over;
      for (const sample of samples) {
        this.frame[this.filled++] = sample;
        if (this.filled < SIZE) continue;
        this.port.postMessage(this.frame, [this.frame.buffer]);
        this.frame = new Float32Array(SIZE);
        this.filled = 0;
      }
      return true;
    }
  },
);
