// Small motion helpers. They play even when the OS asks for less motion (see glass.css).

import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type ChangeEvent } from "react";

/// Plays a CSS animation class again: removing and re-adding it restarts the animation, when the
/// style is worked out in between. Not `offsetWidth`: an SVG element has none, and nothing is
/// worked out. That is a layout there and then: for what one click or one request sets off, not
/// for what many things at once do (the diagrams' boxes: flow.ts).
export function replay(el: Element | null | undefined, className: string) {
  if (!el) return;
  el.classList.remove(className);
  void el.getBoundingClientRect();
  el.classList.add(className);
}

/// Flip a switch with a squish.
export function flip(event: ChangeEvent<HTMLInputElement>, then: (enabled: boolean) => void) {
  const enabled = event.currentTarget.checked;
  const track = event.currentTarget.closest(".mantine-Switch-root")?.querySelector(".mantine-Switch-track");
  replay(track, "tta-squish");
  then(enabled);
}

/// Scrolls `el` to `top` over a moment; what it returns stops it. Not `behavior: "smooth"`: with
/// the OS's animations off the browser jumps there, and the motion here plays regardless.
export function glide(el: HTMLElement, top: number, ms = 450): () => void {
  const from = el.scrollTop;
  const start = performance.now();
  let frame = 0;
  const step = (now: number) => {
    const p = Math.min(1, (now - start) / ms);
    el.scrollTop = from + (top - from) * (1 - Math.pow(1 - p, 3));
    if (p < 1) frame = requestAnimationFrame(step);
  };
  frame = requestAnimationFrame(step);
  return () => cancelAnimationFrame(frame);
}

/// Counts from 0 up to `value` whenever `run` changes (a page load, a refresh).
export function useCountUp(value: number, run: unknown, duration = 900): number {
  const [shown, setShown] = useState(0); // from 0 in the first frame too, not the full amount
  const frame = useRef(0);
  useEffect(() => {
    const start = performance.now();
    const step = (now: number) => {
      const p = Math.min(1, (now - start) / duration);
      setShown(value * (1 - Math.pow(1 - p, 3)));
      if (p < 1) frame.current = requestAnimationFrame(step);
    };
    frame.current = requestAnimationFrame(step);
    return () => cancelAnimationFrame(frame.current);
  }, [value, run, duration]);
  return shown;
}

/// Re-renders every `ms` (live elapsed times, the sparkline's moving window). One clock for each
/// interval, shared by everything that asks for it: the requests that are running tick together,
/// in one render, and not each on a timer of its own (twenty calls at once were two hundred
/// renders a second, each laying the log out again).
export function useNow(ms: number): number {
  const watch = useCallback((changed: () => void) => watchClock(ms, changed), [ms]);
  return useSyncExternalStore(watch, () => clockOf(ms).now);
}

type Clock = { now: number; watchers: Set<() => void>; timer: ReturnType<typeof setInterval> | null };
const clocks = new Map<number, Clock>();

function clockOf(ms: number): Clock {
  let clock = clocks.get(ms);
  if (!clock) clocks.set(ms, (clock = { now: Date.now(), watchers: new Set(), timer: null }));
  return clock;
}

/// The clock runs while somebody watches it.
function watchClock(ms: number, changed: () => void): () => void {
  const clock = clockOf(ms);
  clock.watchers.add(changed);
  if (clock.timer === null) {
    clock.now = Date.now(); // it stood still while nobody looked
    clock.timer = setInterval(() => {
      clock.now = Date.now();
      clock.watchers.forEach((watcher) => watcher());
    }, ms);
  }
  return () => {
    clock.watchers.delete(changed);
    if (clock.watchers.size === 0 && clock.timer !== null) {
      clearInterval(clock.timer);
      clock.timer = null;
    }
  };
}
