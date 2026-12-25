import { Button, CloseButton, Group, NumberInput, SegmentedControl, Select, Stack, Text } from "@mantine/core";
import { EFFORTS, type Effort } from "../../api";
import { useI18n } from "@ui/i18n";
import { Section } from "@ui/pages/settings/Section";
import { num } from "@ui/pages/settings/form";
import type { SectionProps } from "@ui/pages/settings/form";

/// How a requested effort maps to the model's tiers, and thinking budgets to efforts.
export function EffortSection({ form, update }: SectionProps) {
  const { t } = useI18n();
  const { effort } = form;
  return (

    <Section title={t("settings.section.effort")}>
      <div>
        <Text size="sm" fw={500} mb={4}>
          {t("settings.rounding")}
        </Text>
        <SegmentedControl
          data={[
            { value: "up", label: t("settings.rounding.up") },
            { value: "down", label: t("settings.rounding.down") },
          ]}
          value={effort.rounding}
          onChange={(value) => update("effort", { rounding: value as "up" | "down" })}
        />
      </div>
      <div>
        <Text size="sm" fw={500}>
          {t("settings.thresholds")}
        </Text>
        <Text size="xs" c="dimmed" mb="xs">
          {t("settings.thresholds.hint")}
        </Text>
        <Stack gap="xs">
          {effort.budget_thresholds.map((threshold, i) => (
            <Group key={i} gap="xs" wrap="nowrap" align="flex-end">
              <NumberInput
                label={i === 0 ? t("settings.thresholds.below") : undefined}
                value={threshold.below}
                onChange={(value) => {
                  const below = num(value);
                  update("effort", {
                    budget_thresholds: effort.budget_thresholds.map((x, j) => (j === i ? { ...x, below } : x)),
                  });
                }}
                allowDecimal={false}
                style={{ flex: 1 }}
              />
              <Select
                label={i === 0 ? t("settings.thresholds.effort") : undefined}
                data={EFFORTS}
                value={threshold.effort}
                onChange={(value) => {
                  if (!value) return;
                  update("effort", {
                    budget_thresholds: effort.budget_thresholds.map((x, j) =>
                      j === i ? { ...x, effort: value as Effort } : x,
                    ),
                  });
                }}
                allowDeselect={false}
                style={{ flex: 1 }}
              />
              <CloseButton
                aria-label={t("settings.remove")}
                mb={6}
                onClick={() =>
                  update("effort", { budget_thresholds: effort.budget_thresholds.filter((_, j) => j !== i) })
                }
              />
            </Group>
          ))}
          <Group>
            <Button
              size="xs"
              variant="light"
              onClick={() =>
                update("effort", {
                  budget_thresholds: [...effort.budget_thresholds, { below: 0, effort: "MEDIUM" }],
                })
              }
            >
              {t("settings.thresholds.add")}
            </Button>
          </Group>
        </Stack>
      </div>
    </Section>

  );
}
