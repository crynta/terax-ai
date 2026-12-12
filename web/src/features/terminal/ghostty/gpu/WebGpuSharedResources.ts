export type WebGpuSharedResources = {
  readonly device: GPUDevice;
  readonly format: GPUTextureFormat;
  readonly backgroundPipeline: GPURenderPipeline;
  readonly glyphPipeline: GPURenderPipeline;
  readonly bindGroupLayout: GPUBindGroupLayout;
  /** Stands in for the search mask while no search is active. */
  readonly emptyStorage: GPUBuffer;
  readonly generation: number;
};
