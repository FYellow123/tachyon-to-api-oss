import { Input, SegmentedControl } from "@mantine/core";
import type { Settings } from "../../api";
import { Tile } from "../../components/Tile";
import { useI18n } from "../../i18n";
import type { Update } from "./form";

type Props = { form: Settings; update: Update };

/// The window's language. Debug mode and the proxy's address are under "advanced"; the default
/// model and effort are chosen on the status page (and the default model in the tray too).
export function GeneralTile({ form, update }: Props) {
  const { t } = useI18n();
  return (
    <Tile title={t("settings.general")}>
      <Input.Wrapper label={t("settings.language")}>
        <div>
          <SegmentedControl
            data={[
              { value: "auto", label: t("settings.language.auto") },
              { value: "en", label: "English" },
              { value: "ja", label: "日本語" },
              { value: "zh", label: "中文" },
            ]}
            value={form.ui.language}
            onChange={(language) => update("ui", { language: language as Settings["ui"]["language"] })}
          />
        </div>
      </Input.Wrapper>
    </Tile>
  );
}
