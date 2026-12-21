// The "liquid glass" look (2026-11-05): translucent panels with a bright rim over the system's own
// glass (macOS Liquid Glass / Windows 11 Mica, see startup.rs), the company blue as the accent and
// the system fonts. Light and dark follow the OS (MantineProvider defaultColorScheme="auto"); the
// --tta-* variables below are the colors Mantine has no name for (the glass, the flow diagram,
// charts).

import { createTheme, type CSSVariablesResolver, type MantineColorsTuple } from "@mantine/core";
import type { Lang } from "./api";

// CJK text needs the fonts of its own language (Han unification), so they follow the UI language.
// -apple-system is SF Pro on macOS; Segoe UI Variable is Windows 11's (Segoe UI before it).
const TEXT = '-apple-system, BlinkMacSystemFont, "Segoe UI Variable Text", "Segoe UI", Roboto, Helvetica, Arial';
const DISPLAY = '-apple-system, BlinkMacSystemFont, "Segoe UI Variable Display", "Segoe UI", Roboto, Helvetica, Arial';
const CJK: Record<Lang, string> = {
  ja: '"Yu Gothic UI", "Meiryo UI", "Hiragino Sans", "Hiragino Kaku Gothic ProN", ',
  zh: '"Microsoft YaHei UI", "PingFang SC", "Hiragino Sans GB", ',
  en: "",
};

// The company blue (#00A0E0, the app icon's dark blue) at 5. Filled buttons use 7 in light
// (white text on #00A0E0 itself is under 3:1) and 4 in dark (dark text, autoContrast).
const brand: MantineColorsTuple = [
  "#e3f5fd", "#c7eafa", "#92d6f4", "#5cc4f0", "#33b5ea",
  "#00a0e0", "#0084c2", "#0072ad", "#005d8f", "#004a72",
];

// Dark-scheme neutrals: 0 text, 2 dimmed, 4 borders, 5 filled inputs/hover, 6 panels, 7 window.
const dark: MantineColorsTuple = [
  "#f3f4f6", "#c9ced8", "#a5acb8", "#6f7785", "#30353e",
  "#262a31", "#1a1d23", "#111317", "#0c0d10", "#08090b",
];

export function glassTheme(lang: Lang) {
  const cjk = CJK[lang];
  const fontFamily = `${TEXT}, ${cjk}sans-serif`;
  const displayFont = `${DISPLAY}, ${cjk}sans-serif`;
  return createTheme({
    fontFamily,
    headings: { fontFamily: displayFont, fontWeight: "700" },
    colors: { brand, dark },
    primaryColor: "brand",
    primaryShade: { light: 7, dark: 4 },
    autoContrast: true, // dark text on the light blue of the dark scheme
    cursorType: "pointer", // switches, checkboxes and radios: a hand like on buttons (Mantine's default is the arrow)
    defaultRadius: "md",
    radius: { xs: "6px", sm: "10px", md: "14px", lg: "18px", xl: "22px" },
    other: { displayFont },
    components: {
      Card: { defaultProps: { radius: "xl", padding: "lg" } },
      Button: { defaultProps: { radius: "xl" } },
      Badge: { defaultProps: { radius: "xl", variant: "light" }, styles: { root: { textTransform: "none" } } },
      SegmentedControl: { defaultProps: { radius: "xl" } },
      Switch: { defaultProps: { size: "md", withThumbIndicator: false } },
      Input: { defaultProps: { variant: "filled" } },
      Drawer: { defaultProps: { radius: "xl", offset: 10 } },
      Modal: { defaultProps: { radius: "xl" } },
      // The arrow points at the middle of what was clicked, and never sits on the rounded corner
      // (radius lg = 18px): Mantine's default is 5px from the dropdown's edge, on the curve.
      Popover: { defaultProps: { radius: "lg", arrowPosition: "center", arrowOffset: 22 } },
      Combobox: { defaultProps: { radius: "lg" } },
      Accordion: { defaultProps: { radius: "xl" } },
      Alert: { defaultProps: { radius: "lg" } },
      Paper: { defaultProps: { radius: "lg" } },
    },
  });
}

export const glassVariables: CSSVariablesResolver = (theme) => ({
  variables: { "--tta-display": theme.other.displayFont },
  light: {
    // Mantine's "default" buttons and the like: glass instead of an opaque white.
    "--mantine-color-default": "rgba(255, 255, 255, 0.62)",
    "--mantine-color-default-hover": "rgba(255, 255, 255, 0.86)",
    "--mantine-color-default-border": "rgba(20, 22, 27, 0.12)",
    "--tta-bg": "#eef1f5", // the window where there is no system material (glass.css)
    "--tta-tint": "rgba(246, 248, 252, 0.28)", // over macOS's glass, for the text on it
    "--tta-panel": "rgba(255, 255, 255, 0.5)", // the navigation
    "--tta-glass": "rgba(255, 255, 255, 0.72)", // tiles, top
    "--tta-glass-2": "rgba(255, 255, 255, 0.56)", // tiles, bottom
    "--tta-float": "rgba(250, 251, 253, 0.8)", // over the content, blurred: popovers, drawers, the save bar
    "--tta-edge": "rgba(238, 241, 245, 0.72)", // under the page title, over what scrolls beneath it
    "--tta-rim-hi": "rgba(255, 255, 255, 0.95)",
    "--tta-rim-lo": "rgba(255, 255, 255, 0.2)",
    "--tta-shade": "0 1px 2px rgba(20, 30, 50, 0.06), 0 10px 30px rgba(20, 30, 50, 0.1)",
    "--tta-hairline": "rgba(20, 22, 27, 0.1)",
    "--tta-fill": "rgba(118, 118, 128, 0.12)", // inputs and segmented controls on the glass
    "--tta-divider": "rgba(20, 22, 27, 0.08)",
    "--tta-switch-off": "rgba(120, 120, 128, 0.26)",
    "--tta-thumb": "#ffffff",
    "--tta-node": "rgba(255, 255, 255, 0.72)",
    "--tta-accent": "#00a0e0", // switches, the flow diagram, dots, the sparkline, the usage chart
    "--tta-accent-text": "#0072ad", // the accent as text (5.2:1 on white)
    "--tta-ok": "#0b7a46",
    "--tta-warn": "#935800",
    "--tta-err": "#c62828",
    "--tta-idle": "#7f8693",
  },
  dark: {
    "--mantine-color-default": "rgba(255, 255, 255, 0.08)",
    "--mantine-color-default-hover": "rgba(255, 255, 255, 0.14)",
    "--mantine-color-default-border": "rgba(255, 255, 255, 0.12)",
    "--tta-bg": "#121418",
    "--tta-tint": "rgba(20, 22, 28, 0.35)",
    "--tta-panel": "rgba(255, 255, 255, 0.06)",
    "--tta-glass": "rgba(56, 60, 70, 0.58)",
    "--tta-glass-2": "rgba(36, 39, 46, 0.5)",
    "--tta-float": "rgba(38, 41, 48, 0.84)",
    "--tta-edge": "rgba(30, 31, 35, 0.72)",
    "--tta-rim-hi": "rgba(255, 255, 255, 0.3)",
    "--tta-rim-lo": "rgba(255, 255, 255, 0.04)",
    "--tta-shade": "0 10px 30px rgba(0, 0, 0, 0.3)",
    "--tta-hairline": "rgba(255, 255, 255, 0.12)",
    "--tta-fill": "rgba(255, 255, 255, 0.08)",
    "--tta-divider": "rgba(255, 255, 255, 0.08)",
    "--tta-switch-off": "rgba(255, 255, 255, 0.2)",
    "--tta-thumb": "#f4f5f7",
    "--tta-node": "rgba(255, 255, 255, 0.08)",
    "--tta-accent": "#33b5ea",
    "--tta-accent-text": "#5cc4f0",
    "--tta-ok": "#4ade80",
    "--tta-warn": "#fbbf24",
    "--tta-err": "#f87171",
    "--tta-idle": "#7c8492",
  },
});
