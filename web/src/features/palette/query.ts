import { commands } from "@/core/commands";

type NativeQuery = NonNullable<Parameters<typeof commands.paletteQuery>[0]>;
type Scope = Parameters<typeof commands.paletteQuery>[1];
type Command = Omit<
  NonNullable<NativeQuery["commands"]>[number],
  "keywords"
> & {
  keywords?: readonly string[];
};
type Query = Omit<NativeQuery, "commands" | "themes"> & {
  commands?: readonly Command[];
  themes?: Readonly<NonNullable<NativeQuery["themes"]>>;
};

let generation = 0;

export async function queryPalette(query: Query, scope: Scope) {
  const requested = ++generation;
  const catalogue = query.commands?.map(({ id, title, group, keywords }) => ({
    id,
    title,
    group,
    keywords: keywords && [...keywords],
  }));
  try {
    const reply = await commands.paletteQuery(
      {
        ...query,
        commands: catalogue,
        themes: query.themes && [...query.themes],
      },
      scope,
      requested,
    );
    return requested === generation && reply.generation === requested
      ? reply.rows
      : null;
  } catch (error) {
    if (requested === generation) throw error;
    return null;
  }
}

export async function cancelPaletteQuery() {
  await commands.paletteQuery(null, {}, ++generation);
}
