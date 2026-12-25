import { useEffect, useState } from "react";
import { Alert, Badge, Button, CloseButton, CopyButton, Group, Loader, NumberInput, Popover, Stack, Table, Text } from "@mantine/core";
import { api, onMeasure, type Problem, type Capacities, type CapacityRow, type CapacitySource, type MeasureStep, type Measured } from "../../api";
import { capacityText, integer, windowFor, windowText } from "@ui/format";
import { Reveal } from "@ui/components/Reveal";
import { asProblem, useI18n, type MessageKey } from "@ui/i18n";
import { Section } from "@ui/pages/settings/Section";
import { num, type SectionProps } from "@ui/pages/settings/form";

/// The range config.rs accepts for [models] capacity.
const MIN_CAPACITY = 10_000;
const MAX_CAPACITY = 100_000_000;
/// measure.rs MAX_PROBES.
const MAX_PROBES = 8;

export function capacityValid(bytes: number): boolean {
  return Number.isInteger(bytes) && bytes >= MIN_CAPACITY && bytes <= MAX_CAPACITY;
}

export function sourceKey(source: CapacitySource): MessageKey {
  if (source === "override") return "models.source.override";
  if (source === "default") return "models.source.default";
  return "models.source.measured";
}

type Props = SectionProps & {
  /// [models] capacity as saved: the list is reloaded when it changes.
  saved: Record<string, number>;
  /// Changes when the list may be another one: a login (its models, their prices), newer model data.
  refresh: string;
  /// A measurement saved a value: the form and the saved settings take it.
  onMeasured: (model: string, bytes: number) => void;
};

/// Each model's message capacity: the model data's value, this computer's own value, and a
/// measurement with real requests.
export function CapacitySection({ form, update, saved, refresh, onMeasured }: Props) {
  const { t, lang, words } = useI18n();
  const [data, setData] = useState<Capacities | null>(null);
  const [loadError, setLoadError] = useState<Problem | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  const [measuring, setMeasuring] = useState<string | null>(null);
  const [step, setStep] = useState<MeasureStep | null>(null);
  const [result, setResult] = useState<Measured | null>(null);
  const [failure, setFailure] = useState<{ model: string; error: Problem } | null>(null);

  const savedKey = JSON.stringify(saved);
  useEffect(() => {
    api
      .capacities()
      .then((capacities) => {
        setData(capacities);
        setLoadError(null);
      })
      .catch((e) => setLoadError(asProblem(e)));
  }, [savedKey, refresh]);

  useEffect(() => {
    const unlisten = onMeasure(setStep);
    return () => {
      unlisten.then((stop) => stop());
    };
  }, []);

  const overrides = form.models.capacity;
  const nameOf = (id: string) => data?.models.find((m) => m.id === id)?.name ?? id;

  function setOverride(model: string, value: number | null) {
    const next = { ...overrides };
    if (value === null) delete next[model];
    else next[model] = value;
    update("models", { capacity: next });
  }

  async function measure(row: CapacityRow) {
    setConfirming(null);
    setMeasuring(row.id);
    setStep(null);
    setResult(null);
    setFailure(null);
    try {
      const found = await api.measureCapacity(row.id);
      setResult(found);
      onMeasured(found.model, found.capacity);
    } catch (e) {
      setFailure({ model: row.id, error: asProblem(e) });
    } finally {
      setMeasuring(null);
    }
  }

  function confirmText(row: CapacityRow): string {
    const args = { model: row.name, probes: MAX_PROBES };
    if (row.free) return t("settings.capacity.confirm.free", args);
    if (!row.estimate) return t("settings.capacity.confirm.unknown", args);
    const [usual, most] = row.estimate.map((credits) => integer(lang, Math.ceil(credits)));
    return t("settings.capacity.confirm", { ...args, usual, most });
  }

  function progress(): string {
    const model = nameOf(measuring ?? "");
    if (!step || step.model !== measuring) return t("settings.capacity.measuring.first", { model });
    const verdict = t(`settings.capacity.verdict.${step.verdict ?? "error"}` as MessageKey);
    return t("settings.capacity.measuring", { model, step: step.step, bytes: capacityText(lang, step.bytes), verdict });
  }

  const where = data && t(data.remote ? "settings.capacity.where.remote" : "settings.capacity.where.builtin");
  return (
    <Section title={t("settings.section.capacity")} hint={t("settings.capacity.hint")}>
      <Reveal show={!!loadError} gap="sm">
        <Alert color="red">{t("settings.capacity.load_error", { error: words(loadError) })}</Alert>
      </Reveal>
      {!data && !loadError && <Loader size="sm" />}
      {data && (
        <>
          <Text size="xs" c="dimmed">
            {t("settings.capacity.data", { revision: data.revision, date: data.updated, where: where ?? "" })}
          </Text>
          <Table.ScrollContainer minWidth={640}>
            <Table verticalSpacing={6} fz="sm">
              <Table.Thead>
                <Table.Tr>
                  <Table.Th>{t("settings.capacity.col.model")}</Table.Th>
                  <Table.Th>{t("settings.capacity.col.file")}</Table.Th>
                  <Table.Th>{t("settings.capacity.col.override")}</Table.Th>
                  <Table.Th>{t("settings.capacity.col.window")}</Table.Th>
                  <Table.Th />
                </Table.Tr>
              </Table.Thead>
              <Table.Tbody>
                {data.models.map((row) => {
                  const own = overrides[row.id];
                  const bytes = own !== undefined && capacityValid(own) ? own : row.file.bytes;
                  return (
                    <Table.Tr key={row.id}>
                      <Table.Td>
                        <Group gap={6}>
                          <Text size="sm" fw={500}>
                            {row.name}
                          </Text>
                          {!row.usable && (
                            <Badge size="xs" color="gray" variant="light">
                              {t("models.unusable")}
                            </Badge>
                          )}
                        </Group>
                        <Text size="xs" c="dimmed" ff="monospace">
                          {row.id}
                        </Text>
                      </Table.Td>
                      <Table.Td>
                        <Text size="sm">{capacityText(lang, row.file.bytes)}</Text>
                        <Text size="xs" c={row.file.source === "default" ? "orange" : "dimmed"}>
                          {t(sourceKey(row.file.source))}
                        </Text>
                      </Table.Td>
                      <Table.Td>
                        <Group gap={4} wrap="nowrap">
                          <NumberInput
                            size="xs"
                            w={150}
                            value={own ?? ""}
                            placeholder={t("settings.capacity.placeholder")}
                            onChange={(value) => setOverride(row.id, value === "" ? null : num(value))}
                            thousandSeparator=","
                            allowDecimal={false}
                            allowNegative={false}
                            hideControls
                            error={own !== undefined && !capacityValid(own) ? t("settings.capacity.invalid") : undefined}
                          />
                          {own !== undefined && (
                            <CloseButton size="sm" aria-label={t("settings.capacity.reset")} title={t("settings.capacity.reset")} onClick={() => setOverride(row.id, null)} />
                          )}
                        </Group>
                      </Table.Td>
                      <Table.Td>{windowText(windowFor(bytes))}</Table.Td>
                      <Table.Td>
                        <Popover
                          opened={confirming === row.id}
                          onChange={(opened) => setConfirming(opened ? row.id : null)}
                          width={320}
                          position="bottom-end"
                          withArrow
                          shadow="md"
                        >
                          <Popover.Target>
                            <Button
                              size="compact-xs"
                              variant="light"
                              display="none" /* the open-source edition does not measure */ disabled={measuring !== null || !row.usable}
                              loading={measuring === row.id}
                              onClick={() => setConfirming(confirming === row.id ? null : row.id)}
                            >
                              {t("settings.capacity.measure")}
                            </Button>
                          </Popover.Target>
                          <Popover.Dropdown>
                            <Stack gap="xs">
                              <Text size="sm">{confirmText(row)}</Text>
                              <Group justify="flex-end" gap="xs">
                                <Button size="xs" variant="default" onClick={() => setConfirming(null)}>
                                  {t("common.cancel")}
                                </Button>
                                <Button size="xs" onClick={() => measure(row)}>
                                  {t("settings.capacity.start")}
                                </Button>
                              </Group>
                            </Stack>
                          </Popover.Dropdown>
                        </Popover>
                      </Table.Td>
                    </Table.Tr>
                  );
                })}
              </Table.Tbody>
            </Table>
          </Table.ScrollContainer>
        </>
      )}
      <Reveal show={!!measuring} gap="sm">
        <Group gap="xs">
          <Loader size="xs" />
          <Text size="sm">{progress()}</Text>
        </Group>
      </Reveal>
      <Reveal show={!!result} gap="sm">
        {result && (
          <Alert color="green">
            <Stack gap="xs">
              <Text size="sm">
                {t("settings.capacity.measured", { model: nameOf(result.model), bytes: capacityText(lang, result.capacity), probes: result.probes })}
              </Text>
              <Group>
                <CopyButton value={`"${result.model}": { "capacity": ${result.capacity}, "measured": "${result.measured}" }`}>
                  {({ copied, copy }) => (
                    <Button size="compact-xs" variant="light" color={copied ? "teal" : undefined} onClick={copy}>
                      {copied ? t("common.copied") : t("settings.capacity.copy")}
                    </Button>
                  )}
                </CopyButton>
              </Group>
            </Stack>
          </Alert>
        )}
      </Reveal>
      <Reveal show={!!failure} gap="sm">
        {failure && <Alert color="red">{t("settings.capacity.failed", { model: nameOf(failure.model), error: words(failure.error) })}</Alert>}
      </Reveal>
    </Section>
  );
}
