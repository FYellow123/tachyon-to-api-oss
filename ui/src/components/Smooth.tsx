import { useLayoutEffect, useRef, type ReactNode } from "react";

const MS = 350;
const EASE = "cubic-bezier(0.2, 0.8, 0.2, 1)"; // --tta-ease

/// A window being resized re-wraps everything: that is followed at once, not smoothed.
let windowResized = 0;
window.addEventListener("resize", () => {
  windowResized = performance.now();
});

type Props = {
  /// What to smooth. "width" is for one line of text in a row (the content does not wrap).
  axis?: "height" | "width";
  children?: ReactNode;
};

/// A box around content whose size changes with what it says (a text that may take another line,
/// a list that grows): when the content's size changes, the box goes there over a moment, so
/// what is beside or under it slides instead of jumping. Content that comes and goes as a whole
/// is a `Reveal`'s, which also keeps it on screen while closing.
export function Smooth({ axis = "height", children }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const outer = box.current;
    const inner = content.current;
    if (!outer || !inner) return;
    const clip = axis === "height" ? "overflowY" : "overflowX";
    let before: number | null = null; // null: not seen yet, or hidden with its page
    let running: Animation | null = null;
    // Called after layout and before the paint, so the new size is never shown unanimated.
    const observer = new ResizeObserver(() => {
      const shown = inner.offsetWidth > 0;
      const size = inner.getBoundingClientRect()[axis]; // with its fraction: no half pixel to snap at the end
      const from = running ? outer.getBoundingClientRect()[axis] : before;
      before = shown ? size : null;
      if (!shown || from === null || from === size || performance.now() - windowResized < 200) return;
      running?.cancel();
      outer.style[clip] = "clip"; // along the axis only: a focus ring or a shadow may reach out across it
      const animation = outer.animate({ [axis]: [`${from}px`, `${size}px`] }, { duration: MS, easing: EASE });
      running = animation;
      animation.onfinish = animation.oncancel = () => {
        if (running !== animation) return;
        running = null;
        outer.style[clip] = "";
      };
    });
    observer.observe(inner);
    return () => {
      observer.disconnect();
      running?.cancel();
    };
  }, [axis]);
  return (
    <div ref={box} className="tta-smooth" data-axis={axis}>
      <div ref={content}>{children}</div>
    </div>
  );
}
