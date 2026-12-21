// What the two diagrams share (the routing one on the status page, the MCP page's): their lines,
// and the dots that run along them.

import { useEffect, useRef, type RefObject } from "react";

const NS = "http://www.w3.org/2000/svg";

export type Point = [number, number];

/// An orthogonal path through the points, its corners rounded.
export function ortho(points: Point[], radius = 8): string {
  let d = `M${points[0][0]} ${points[0][1]}`;
  for (let i = 1; i < points.length - 1; i++) {
    const [px, py] = points[i - 1];
    const [qx, qy] = points[i];
    const [nx, ny] = points[i + 1];
    const [ax, ay] = [Math.sign(qx - px), Math.sign(qy - py)];
    const [bx, by] = [Math.sign(nx - qx), Math.sign(ny - qy)];
    // A corner between two stretches of one line is no corner.
    if (ax === bx && ay === by) continue;
    // No wider than the shorter of the two stretches it joins.
    const r = Math.min(radius, Math.abs(qx - px) + Math.abs(qy - py), Math.abs(nx - qx) + Math.abs(ny - qy));
    d += ` L${qx - ax * r} ${qy - ay * r} Q${qx} ${qy} ${qx + bx * r} ${qy + by * r}`;
  }
  const [lx, ly] = points[points.length - 1];
  return `${d} L${lx} ${ly}`;
}

/// Whether a diagram is where it can be seen: on the open page, and not scrolled out of the
/// window. An observer keeps it, so that a dot need not ask the layout: asking (getClientRects)
/// makes the browser lay the page out there and then, and with a dot for every call that was
/// hundreds of layouts a second while the log under the diagram was changing.
export function useOnScreen(target: RefObject<Element | null>): RefObject<boolean> {
  const seen = useRef(false);
  useEffect(() => {
    const el = target.current;
    if (!el) return;
    const observer = new IntersectionObserver((entries) => {
      seen.current = entries[entries.length - 1].isIntersecting;
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [target]);
  return seen;
}

/// A dot along `path` in a second, in the `layer` of a diagram that is `seen` (useOnScreen); each
/// of `flashes` lights its box when the dot gets there. `back`: the smaller dot of an answer.
export function sendDot(seen: boolean, layer: SVGGElement | null, path: string, back: boolean, flashes: [Element | null | undefined, number][]) {
  // Not while nobody can see it, or the window is in the tray.
  if (!seen || !layer || document.hidden) return;
  const dot = document.createElementNS(NS, "circle");
  dot.setAttribute("r", back ? "3.5" : "4.5");
  dot.setAttribute("class", back ? "pkt back" : "pkt");
  const motion = document.createElementNS(NS, "animateMotion");
  motion.setAttribute("dur", "1s");
  motion.setAttribute("fill", "freeze");
  motion.setAttribute("begin", "indefinite");
  motion.setAttribute("path", path);
  dot.appendChild(motion);
  layer.appendChild(dot);
  try {
    motion.beginElement();
  } catch {
    dot.remove();
    return;
  }
  for (const [box, ms] of flashes) setTimeout(() => flash(box), ms);
  setTimeout(() => dot.remove(), 1050);
}

const FLASH_MS = 500; // "tta-node-flash" and "tta-box-flash" (status.css)

/// Lights a box for a moment. A box that is lit stays so for the dots that arrive meanwhile: the
/// class is taken off when its animation is over, and the next dot puts it on again. Not taken
/// off and put on at once to start it again (fx.ts, `replay`): that needs the style worked out
/// in between, a layout for every dot.
function flash(box: Element | null | undefined) {
  if (!box || box.classList.contains("flash")) return;
  box.classList.add("flash");
  setTimeout(() => box.classList.remove("flash"), FLASH_MS + 50);
}
