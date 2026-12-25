import { Group, NumberInput, Switch, TagsInput, TextInput } from "@mantine/core";
import { useI18n } from "@ui/i18n";
import { Section } from "@ui/pages/settings/Section";
import { num } from "@ui/pages/settings/form";
import type { SectionProps } from "@ui/pages/settings/form";

/// The connection to Tachyon and the login.
export function TachyonSection({ form, update }: SectionProps) {
  const { t } = useI18n();
  const { tachyon, login } = form;
  return (

    <Section title={t("settings.section.tachyon")}>
      <TextInput
        label={t("settings.base_url")}
        value={tachyon.base_url}
        onChange={(event) => update("tachyon", { base_url: event.currentTarget.value })}
      />
      <TextInput
        label={t("settings.workspace")}
        value={tachyon.workspace}
        onChange={(event) => update("tachyon", { workspace: event.currentTarget.value })}
        w={260}
      />
      <TextInput
        label={t("settings.chat_section")}
        description={t("settings.chat_section.hint")}
        placeholder="Tachyon to API"
        maxLength={100}
        value={tachyon.section}
        onChange={(event) => update("tachyon", { section: event.currentTarget.value })}
        w={260}
      />
      <Switch
        label={t("settings.delete_sessions")}
        checked={tachyon.delete_sessions}
        onChange={(event) => update("tachyon", { delete_sessions: event.currentTarget.checked })}
      />
      <Switch
        label={t("settings.reuse_sessions")}
        description={t("settings.reuse_sessions.hint")}
        checked={tachyon.reuse_sessions}
        onChange={(event) => update("tachyon", { reuse_sessions: event.currentTarget.checked })}
      />
      <Switch
        label={t("settings.shared_prefix")}
        description={t("settings.shared_prefix.hint")}
        checked={tachyon.reuse_sessions && tachyon.shared_prefix}
        disabled={!tachyon.reuse_sessions}
        onChange={(event) => update("tachyon", { shared_prefix: event.currentTarget.checked })}
      />
      <TagsInput
        label={t("settings.tool_namespaces")}
        description={t("settings.tool_namespaces.hint")}
        value={tachyon.tool_namespaces}
        onChange={(value) => update("tachyon", { tool_namespaces: value })}
        error={tachyon.tool_namespaces.length === 0 ? t("settings.tool_namespaces.empty") : undefined}
      />
      <TextInput
        label={t("settings.time_zone")}
        description={t("settings.time_zone.hint")}
        placeholder="Asia/Tokyo"
        value={tachyon.time_zone}
        onChange={(event) => update("tachyon", { time_zone: event.currentTarget.value })}
        w={260}
      />
      <Group grow align="flex-start">
        <NumberInput
          label={t("settings.timeout")}
          value={tachyon.timeout_seconds}
          onChange={(value) => update("tachyon", { timeout_seconds: num(value) })}
          min={1}
          max={86400}
          allowNegative={false}
        />
        <NumberInput
          label={t("settings.session_pool")}
          description={t("settings.session_pool.hint")}
          inputWrapperOrder={["label", "input", "description", "error"]} // keeps the row's inputs level
          value={tachyon.session_pool}
          onChange={(value) => update("tachyon", { session_pool: num(value) })}
          min={0}
          max={10}
          allowDecimal={false}
          allowNegative={false}
        />
        <NumberInput
          label={t("settings.login_timeout")}
          value={login.timeout_seconds}
          onChange={(value) => update("login", { timeout_seconds: num(value) })}
          min={10}
          max={86400}
          allowNegative={false}
        />
      </Group>
    </Section>

  );
}
