import { commands } from "@/core/commands";

type NativeQuery = NonNullable<Parameters<typeof commands.paletteQuery>[0]>;
type Scope = Parameters<typeof commands.paletteQuery>[1];
type Command = NonNullable<NativeQuery["commands"]>[number] & {
  disabledReason?: string;
};
type Query = Omit<NativeQuery, "commands"> & { commands?: readonly Command[] };

let generation = 0;

export async function queryPalette(query: Query, scope: Scope) {
  const requested = ++generation;
  const catalogue = query.commands
    ?.filter((item) => !item.disabledReason)
    .map(({ id, title, group, keywords }) => ({ id, title, group, keywords }));
  try {
    const reply = await commands.paletteQuery(
      { ...query, commands: catalogue },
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
