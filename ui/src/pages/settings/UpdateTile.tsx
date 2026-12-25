import { Button, Group, Text } from "@mantine/core";
import { api, type Problem, type Status } from "../../api";
import { Smooth } from "../../components/Smooth";
import { Tile } from "../../components/Tile";
import { asProblem, useI18n } from "../../i18n";

type Props = { status: Status; onError: (error: Problem | null) => void };

/// The running version and the update check; a downloaded update can be installed at once.
export function UpdateTile({ status, onError }: Props) {
  const { t, words } = useI18n();
  const updateState = status.update;
  const updateText =
    updateState.state === "off"
      ? t("settings.update.off")
      : updateState.state === "checking"
        ? t("settings.update.checking")
        : updateState.state === "latest"
          ? t("settings.update.latest", { time: updateState.checked })
          : updateState.state === "downloading"
            ? t("settings.update.downloading", { version: updateState.version })
            : updateState.state === "ready"
              ? t("settings.update.ready", { version: updateState.version })
              : t("settings.update.failed", { error: words(updateState.error) });

  return (

    <Tile>
      <Text fw={750} className="tta-display">
        {t("settings.section.update")}
      </Text>
      <Text size="xs" c="dimmed" mb="sm">
        {t("settings.update.hint")}
      </Text>
      <Group justify="space-between" wrap="nowrap" align="flex-start">
        <div style={{ minWidth: 0 }}>
          <Text size="sm" fw={500}>
            {t("settings.update.version", { version: status.version })}
          </Text>
          <Smooth>
            <Text
              size="sm"
              c={updateState.state === "failed" ? "red.7" : updateState.state === "ready" ? "teal.7" : "dimmed"}
              style={{ wordBreak: "break-word" }}
            >
              {updateText}
            </Text>
          </Smooth>
        </div>
        {updateState.state === "ready" ? (
          // Quitting already (waiting for requests): another quit would interrupt them.
          <Button
            size="xs"
            onClick={() => api.installUpdate().catch((e) => onError(asProblem(e)))}
            disabled={status.quitting !== null}
          >
            {t("settings.update.install")}
          </Button>
        ) : (
          <Button
            variant="default"
            size="xs"
            onClick={() => api.checkUpdate().catch((e) => onError(asProblem(e)))}
            loading={updateState.state === "checking" || updateState.state === "downloading"}
            disabled={updateState.state === "off"}
          >
            {t("settings.update.check")}
          </Button>
        )}
      </Group>
    </Tile>

  );
}
