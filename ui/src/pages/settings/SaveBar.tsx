import { Button, Group, Paper, Text } from "@mantine/core";
import type { Problem } from "../../api";
import { useI18n } from "../../i18n";

type Props = {
  dirty: boolean;
  valid: boolean;
  saving: boolean;
  done: boolean;
  saveError: Problem | null;
  onSave: () => void;
  onRevert: () => void;
};

/// Floats in while there are unsaved changes, and briefly after saving.
export function SaveBar({ dirty, valid, saving, done, saveError, onSave, onRevert }: Props) {
  const { t, words } = useI18n();
  return (

    <Paper
      className="tta-savebar"
      data-hidden={!dirty && !saveError && !done ? true : undefined}
      shadow="lg"
      p="sm"
      radius="xl"
    >
      <Group justify="space-between" wrap="nowrap">
        <div style={{ minWidth: 0 }}>
          {saveError ? (
            <Text size="sm" c="red.7" style={{ wordBreak: "break-word" }}>
              {t("settings.save_error", { error: words(saveError) })}
            </Text>
          ) : done ? (
            <Text size="sm" c="teal.7">
              {t("settings.saved")}
            </Text>
          ) : dirty ? (
            <Text size="sm" c="dimmed">
              {t("settings.unsaved")}
            </Text>
          ) : null}
        </div>
        <Group gap="xs" wrap="nowrap">
          <Button
            variant="default"
            disabled={!dirty || saving}
            onClick={onRevert}
          >
            {t("settings.revert")}
          </Button>
          <Button onClick={onSave} loading={saving} disabled={!dirty || !valid}>
            {t("settings.save")}
          </Button>
        </Group>
      </Group>
    </Paper>

  );
}
