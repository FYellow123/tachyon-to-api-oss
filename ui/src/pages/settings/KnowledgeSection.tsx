import { TextInput } from "@mantine/core";
import { SERVICES } from "../../api";
import { serviceName, useI18n } from "../../i18n";
import type { SectionProps } from "./form";
import { Section } from "./Section";

/// An address the app takes: none (the company's own is used then) or one with its http(s)://.
export function addressValid(url: string): boolean {
  return url.trim() === "" || /^https?:\/\//.test(url.trim());
}

/// Where Confluence, Jira, Bitbucket, Backlog and SharePoint are served (the company's addresses
/// by default).
export function KnowledgeSection({ form, update }: SectionProps) {
  const { t } = useI18n();
  return (
    <Section title={t("settings.section.knowledge")}>
      {[...SERVICES, "sharepoint" as const].map((service) => {
        const value = form.knowledge[service];
        return (
          <TextInput
            key={service}
            label={t("settings.knowledge.url", { service: serviceName(service) })}
            value={value.url}
            onChange={(event) => update("knowledge", { [service]: { ...value, url: event.currentTarget.value } })}
            error={addressValid(value.url) ? undefined : t("settings.knowledge.url.invalid")}
          />
        );
      })}
    </Section>
  );
}
