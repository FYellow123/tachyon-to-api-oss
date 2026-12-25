import React, { type ReactNode } from "react";
import ReactDOM from "react-dom/client";
import "@mantine/core/styles.css";
import "./glass.css";
import { addTexts, type AppMessages } from "./i18n";
import { UpdateWindow } from "./UpdateWindow";

/// What the main window is made of (startup.rs): the system material under the page, and whether
/// the title bar is drawn over the page (macOS). Unset in a plain browser.
declare global {
  interface Window {
    __TTA_WINDOW__?: { material: "glass" | "mica" | null; titleBar: "overlay" | "system" };
  }
}
const facts = window.__TTA_WINDOW__;
if (facts?.material) document.documentElement.dataset.material = facts.material;
if (facts?.titleBar === "overlay") document.documentElement.dataset.titleBar = "overlay";

// The progress window of an update being installed shows its own small page (UpdateWindow.tsx).
const update = window.__TTA_UPDATE__;

/// Show the app: `icon` is its brand mark, `texts` what only it says.
export function mount(app: ReactNode, icon: string, texts: AppMessages) {
  addTexts(texts);
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>{update ? <UpdateWindow facts={update} icon={icon} /> : app}</React.StrictMode>,
  );
}
