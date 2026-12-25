import { useRef, type CSSProperties, type ReactNode } from "react";
import { getSpacing, type MantineSpacing } from "@mantine/core";

type Props = {
  show: boolean;
  /// The gap of the Stack (or flex column) it is a child of: while closed it takes that gap back,
  /// so it leaves no trace there.
  gap?: MantineSpacing;
  children?: ReactNode;
};

/// Something that is only there some of the time (a progress bar, a warning, an error): it opens
/// and closes over a moment, so what is under it slides instead of jumping (glass.css). While it
/// closes it keeps showing what it showed last; the children given while `show` is false are not
/// rendered, but they are still evaluated, so they must not rely on what `show` stands for.
/// Not inside a `Smooth`: that one would run after every frame of this one.
export function Reveal({ show, gap, children }: Props) {
  const last = useRef<ReactNode>(null);
  if (show) last.current = children;
  // Always set: a Reveal inside another must not inherit its gap.
  const style = { "--tta-reveal-gap": gap === undefined ? "0px" : getSpacing(gap) } as CSSProperties;
  return (
    <div className="tta-reveal" data-closed={!show || undefined} inert={!show} style={style}>
      <div>{last.current}</div>
    </div>
  );
}
