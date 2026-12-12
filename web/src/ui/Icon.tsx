import { dynamic, type JSX } from "@solidjs/web";
import { createMemo, For, omit } from "solid-js";

type IconData = readonly (readonly [
  string,
  Readonly<Record<string, number | string>>,
])[];

type IconProps = JSX.IntrinsicElements["svg"] & {
  icon: IconData;
  size?: number | string;
  strokeWidth?: number;
  absoluteStrokeWidth?: boolean;
  altIcon?: IconData;
  showAlt?: boolean;
  primaryColor?: string;
  secondaryColor?: string;
  disableSecondaryOpacity?: boolean;
};

export function Icon(props: IconProps) {
  const rest = omit(
    props,
    "icon",
    "size",
    "strokeWidth",
    "absoluteStrokeWidth",
    "altIcon",
    "showAlt",
    "color",
    "primaryColor",
    "secondaryColor",
    "disableSecondaryOpacity",
  );
  const size = () => props.size ?? 24;
  const color = () => props.primaryColor || props.color || "currentColor";
  const strokeWidth = createMemo(() => {
    const width = props.strokeWidth;
    return width === undefined || !props.absoluteStrokeWidth
      ? width
      : (width * 24) / Number(size());
  });
  const paths = createMemo(() =>
    [...(props.showAlt && props.altIcon ? props.altIcon : props.icon)].sort(
      ([, a], [, b]) =>
        Number(b.opacity !== undefined) - Number(a.opacity !== undefined),
    ),
  );

  return (
    // biome-ignore lint/a11y/noSvgWithoutTitle: Icons are decorative by default and accept caller-provided accessible names.
    <svg
      xmlns="http://www.w3.org/2000/svg"
      width={size()}
      height={size()}
      viewBox="0 0 24 24"
      aria-hidden={
        props.role || props["aria-label"] || props["aria-labelledby"]
          ? undefined
          : "true"
      }
      fill="none"
      color={color()}
      stroke={strokeWidth() === undefined ? undefined : "currentColor"}
      stroke-width={strokeWidth()}
      {...rest}
    >
      <For each={paths()}>
        {([tag, attributes]) => {
          const Primitive = dynamic(() => tag as "path", { static: true });
          const {
            key: _key,
            strokeWidth: width,
            strokeLinecap: cap,
            strokeLinejoin: join,
            fillRule,
            clipRule,
            stroke,
            fill,
            ...path
          } = attributes;
          const layerColor = () => {
            const secondary = props.secondaryColor;
            if (secondary)
              return path.opacity === undefined ? color() : secondary;
          };
          const pathStroke = () => {
            if (stroke !== undefined && layerColor()) return layerColor();
            if (strokeWidth() !== undefined) return "currentColor";
            return stroke === undefined ? undefined : String(stroke);
          };
          const pathFill = () => {
            if (stroke === undefined && layerColor()) return layerColor();
            return fill === undefined ? undefined : String(fill);
          };
          return (
            <Primitive
              {...path}
              stroke={pathStroke()}
              fill={pathFill()}
              stroke-width={strokeWidth() ?? width}
              stroke-linecap={
                cap as JSX.IntrinsicElements["path"]["stroke-linecap"]
              }
              stroke-linejoin={
                join as JSX.IntrinsicElements["path"]["stroke-linejoin"]
              }
              fill-rule={fillRule as JSX.IntrinsicElements["path"]["fill-rule"]}
              clip-rule={clipRule as JSX.IntrinsicElements["path"]["clip-rule"]}
              opacity={props.disableSecondaryOpacity ? undefined : path.opacity}
            />
          );
        }}
      </For>
    </svg>
  );
}
