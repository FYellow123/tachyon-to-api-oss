import { Input, SegmentedControl } from "@mantine/core";
import { EFFORTS, type Effort, type Status } from "../../api";
import { Tile } from "../../components/Tile";
import { useI18n } from "../../i18n";
import { ModelSelect } from "./ModelSelect";

type Props = {
  status: Status;
  busy: ReadonlySet<string>;
  onModel: (model: string) => void;
  onEffort: (effort: Effort) => void;
};

/// The default model and effort, which the routed clients follow.
export function DefaultModelTile({ status, busy, onModel, onEffort }: Props) {
  const { t } = useI18n();
  const quitting = status.quitting !== null;
  // The effort is the fallback for every model, so a tier the default model does not take stays
  // selectable and is only marked (the user's choice, 2026-11-25). A model that is not among the
  // choices (set in config.toml) marks nothing.
  const choice = status.model_choices.find((c) => c.id === status.default_model);
  const efforts = EFFORTS.map((effort) => {
    if (!choice || choice.efforts.includes(effort)) return { value: effort, label: effort };
    const key = choice.efforts.length > 0 ? "status.default_effort.unsupported" : "status.default_effort.none";
    return {
      value: effort,
      label: (
        <span className="tta-effort-off" title={t(key, { model: choice.label })}>
          {effort}
        </span>
      ),
    };
  });
  return (

    <Tile title={t("status.default_model")}>
      <ModelSelect
        description={t("status.default_model.hint")}
        choices={status.model_choices}
        value={status.default_model}
        disabled={quitting || busy.has("model")}
        onChange={onModel}
      />
      <Input.Wrapper label={t("status.default_effort")} description={t("status.default_effort.hint")} mt="md">
        <div>
          <SegmentedControl
            data={efforts}
            value={status.default_effort}
            disabled={quitting || busy.has("effort")}
            onChange={(effort) => onEffort(effort as Effort)}
            size="xs"
            mt={6}
            fullWidth
          />
        </div>
      </Input.Wrapper>
    </Tile>

  );
}
