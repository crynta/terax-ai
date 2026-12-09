declare module "virtual:terax-file-icon-assets" {
  export const directory: string;
  export const files: readonly [
    slug: string,
    names: string[],
    extensions: string[],
    languages: string[],
  ][];
  export const folders: readonly [
    closed: string | null,
    open: string | null,
    names: string[],
  ][];
}
