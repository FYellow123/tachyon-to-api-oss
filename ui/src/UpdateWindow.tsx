// The progress window of an update being installed (src-tauri/src/update/install.rs): the main
// window's material, theme and brand, in a small window without a title bar. On Windows it
// belongs to the update process, not to the app, which has exited by then.

import { useEffect, useMemo, useState } from "react";
import { Button, MantineProvider, Text } from "@mantine/core";
import { invoke } from "@tauri-apps/api/core";
import type { Lang, Problem } from "./api";
import { problemText, translator } from "./i18n";
import { glassTheme, glassVariables } from "./theme";

/// Stage in install.rs. The installer reports no percentage, so there is none to show.
export type UpdateStage = { stage: "installing" } | { stage: "starting" } | { stage: "failed"; error: Problem };
/// What install.rs puts into the page before it loads.
export type UpdateFacts = { version: string; lang: Lang; state: UpdateStage };

declare global {
  interface Window {
    __TTA_UPDATE__?: UpdateFacts;
    /// Called by install.rs as the stage changes (and again while it waits).
    __ttaUpdateStage?: (state: UpdateStage) => void;
  }
}

export function UpdateWindow({ facts, icon }: { facts: UpdateFacts; icon: string }) {
  const [state, setState] = useState(facts.state);
  const t = useMemo(() => translator(facts.lang), [facts.lang]);
  const theme = useMemo(() => glassTheme(facts.lang), [facts.lang]);

  useEffect(() => {
    document.documentElement.lang = facts.lang === "zh" ? "zh-CN" : facts.lang;
    // The same stage arrives again and again: keep the state object when nothing changed.
    window.__ttaUpdateStage = (next) =>
      setState((now) => (JSON.stringify(now) === JSON.stringify(next) ? now : next));
    return () => {
      delete window.__ttaUpdateStage;
    };
  }, [facts.lang]);

  const failed = state.stage === "failed";
  return (
    <MantineProvider theme={theme} cssVariablesResolver={glassVariables} defaultColorScheme="auto">
      <div className="tta-update">
        <div className="tta-update-brand tta-display">
          <img src={icon} alt="" />
          Tachyon to API
        </div>
        <div className="tta-update-body">
          <Text fw={600} c={failed ? "red.7" : undefined}>
            {failed
              ? t("update.failed", { version: facts.version })
              : state.stage === "starting"
                ? t("update.starting", { app: t("app.title") })
                : t("update.installing", { version: facts.version })}
          </Text>
          {failed ? (
            <>
              <Text size="xs" c="dimmed" lineClamp={2} title={problemText(state.error, facts.lang)}>
                {t("update.failed_hint")} {problemText(state.error, facts.lang)}
              </Text>
              <Button size="xs" mt={10} onClick={() => invoke("dismiss_update_window")}>
                {t("update.open", { app: t("app.title") })}
              </Button>
            </>
          ) : (
            <div className="tta-update-flow" role="progressbar" aria-busy="true" />
          )}
        </div>
      </div>
    </MantineProvider>
  );
}
