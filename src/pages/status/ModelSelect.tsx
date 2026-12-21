import { Select } from "@mantine/core";
import type { ModelChoice } from "../../api";
import { familyName, useI18n } from "../../i18n";

type Props = {
  choices: ModelChoice[];
  value: string;
  onChange: (id: string) => void;
  label?: string;
  description?: string;
  disabled?: boolean;
};

/// The default model: the "latest:FAMILY" choices first, then every Tachyon chat model.
export function ModelSelect({ choices, value, onChange, label, description, disabled }: Props) {
  const { t } = useI18n();
  const latest = choices
    .filter((c) => c.family !== null)
    .map((c) => ({
      value: c.id,
      label: t("model.latest", { family: familyName(c.family ?? ""), current: c.label }),
    }));
  const all = choices.filter((c) => c.family === null).map((c) => ({ value: c.id, label: c.label }));
  if (value && !choices.some((c) => c.id === value)) {
    all.unshift({ value, label: value }); // set in config.toml but not offered by Tachyon now
  }
  const data = [
    { group: t("model.group.latest"), items: latest },
    { group: t("model.group.all"), items: all },
  ].filter((group) => group.items.length > 0);
  return (
    <Select
      label={label}
      description={description}
      data={data}
      value={value}
      onChange={(id) => id && onChange(id)}
      allowDeselect={false}
      searchable
      maxDropdownHeight={360}
      disabled={disabled}
      comboboxProps={{ withinPortal: true }}
    />
  );
}
