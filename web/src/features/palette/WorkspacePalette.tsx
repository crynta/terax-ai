import { reportError } from "@/app/close";
import { paletteActions } from "@/features/palette/actions";
import { ShellPalette } from "@/features/palette/ShellPalette";
import { useTheme } from "@/features/theme/ThemeProvider";
import { listBuiltinThemes } from "@shared/modules/theme/themes";
import { type ComponentProps, createMemo } from "solid-js";

type Props = Parameters<typeof paletteActions>[0] &
  Pick<
    ComponentProps<typeof ShellPalette>,
    | "initialMode"
    | "env"
    | "showHidden"
    | "onOpenFile"
    | "onDismiss"
    | "insertCommand"
  >;

export default function WorkspacePalette(props: Props) {
  const theme = useTheme();
  const actions = createMemo(() => paletteActions(props));
  const themes = createMemo(() =>
    [...listBuiltinThemes(), ...theme.customThemes].map(({ id, name }) => ({
      id,
      name,
    })),
  );
  return (
    <ShellPalette
      initialMode={props.initialMode}
      root={props.root}
      env={props.env}
      showHidden={props.showHidden}
      actions={actions()}
      onOpenFile={props.onOpenFile}
      onOpenContentHit={props.onOpenFile}
      insertCommand={props.insertCommand}
      themes={themes()}
      themeId={theme.themeId}
      onPreviewTheme={theme.previewThemeId}
      onCommitTheme={(id) => void theme.setThemeId(id).catch(reportError)}
      onDismiss={props.onDismiss}
    />
  );
}
