type Grid = { cols: number; rows: number; viewport?: object | null };

function geometry({ cols, rows, viewport }: Grid, metrics: object, dpr: number) {
  return JSON.stringify([cols, rows, viewport, metrics, dpr]);
}

export function guardCaptureGeometry(grid: Grid, metrics: object, dpr: number) {
  const before = geometry(grid, metrics, dpr);
  return (current: Grid, cells: object, ratio: number) => {
    if (geometry(current, cells, ratio) !== before) {
      throw new Error("Terminal geometry changed during WebGPU capture");
    }
  };
}
