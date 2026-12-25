import { Button, CloseButton, Group, TextInput } from "@mantine/core";
import { useI18n } from "@ui/i18n";
import { Section } from "@ui/pages/settings/Section";
import type { SectionProps } from "@ui/pages/settings/form";

/// Model aliases: client model names (patterns) to Tachyon models.
export function AliasSection({ form, update }: SectionProps) {
  const { t } = useI18n();
  const { models } = form;
  return (

    <Section title={t("settings.section.aliases")} hint={t("settings.aliases.hint")}>
      {models.aliases.map((alias, i) => (
        <Group key={i} gap="xs" wrap="nowrap" align="flex-end">
          <TextInput
            label={i === 0 ? t("settings.aliases.pattern") : undefined}
            value={alias.pattern}
            onChange={(event) => {
              const pattern = event.currentTarget.value;
              update("models", { aliases: models.aliases.map((a, j) => (j === i ? { ...a, pattern } : a)) });
            }}
            style={{ flex: 1 }}
          />
          <TextInput
            label={i === 0 ? t("settings.aliases.target") : undefined}
            value={alias.target}
            onChange={(event) => {
              const target = event.currentTarget.value;
              update("models", { aliases: models.aliases.map((a, j) => (j === i ? { ...a, target } : a)) });
            }}
            style={{ flex: 1 }}
          />
          <CloseButton
            aria-label={t("settings.remove")}
            mb={6}
            onClick={() => update("models", { aliases: models.aliases.filter((_, j) => j !== i) })}
          />
        </Group>
      ))}
      <Group>
        <Button
          size="xs"
          variant="light"
          onClick={() => update("models", { aliases: [...models.aliases, { pattern: "", target: "" }] })}
        >
          {t("settings.aliases.add")}
        </Button>
      </Group>
    </Section>

  );
}
